//! The audit log (Settings → Administration; the web's `pages/settings/AuditLog.tsx`): retained
//! evidence, read fifty at a time at a fixed cutoff, filtered in the side sheet with date fields.
//! The server produces both export formats, so loaded rows never limit an export.
mod model;
mod render;
use crate::{
    kit::{
        date_field::DateField,
        field::{Choice, Opt},
        sheet::Return,
    },
    nav::Route,
    net::NetError,
    pages::{Page, ViewState},
    shell::{agent_panel::Anchor, state::AppState},
};
use gpui::{App, Context, Entity, FocusHandle, Focusable, ScrollHandle, Window, prelude::*};
use gpui_component::input::InputState;
use model::*;
use serde_json::Value;

/// The filters the sheet offers as choices, with their words.
const CHOICES: [(&str, &str); 5] = [
    ("integration_id", "Integrator"),
    ("account_id", "Account"),
    ("data_type", "Data type"),
    ("outcome", "Outcome"),
    ("privacy", "Privacy use"),
];

/// The identifiers a related-activity link fills in, kept as typed text.
const IDS: [(&str, &str); 2] = [
    ("actor_token_id", "Credential ID"),
    ("request_id", "Request ID"),
];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Entry {
    Details,
    Related,
    Credential,
    Access,
    Session,
    Copy,
}

struct Editor {
    since: Entity<DateField>,
    until: Entity<DateField>,
    choices: Vec<(&'static str, Choice)>,
    ids: Vec<(&'static str, &'static str, Entity<InputState>)>,
    extra: bool,
}

struct AuditView {
    filters: Filters,
    focused: usize,
}

pub struct AuditPage {
    state: Entity<AppState>,
    section: String,
    focus: FocusHandle,
    list: FocusHandle,
    sheet_focus: FocusHandle,
    sheet_return: Return,
    scroll: ScrollHandle,
    grant: std::sync::Weak<crate::grant::Grant>,
    busy: bool,
    generation: u64,
    banner: Option<(crate::kit::notice::Kind, String, String)>,
    form_error: Option<String>,
    filters: Filters,
    editor: Option<Editor>,
    options: Value,
    options_failed: bool,
    rows: Vec<Value>,
    cursor: Option<String>,
    focused: usize,
    details: Option<usize>,
    anchors: crate::pages::access::rows::Anchors,
    menu: Option<(usize, crate::kit::menu::Menu<Entry>)>,
    loaded: bool,
}

fn initial() -> Filters {
    let mut q = preset(7);
    q.insert("view", "sharing".into());
    q
}

impl AuditPage {
    pub fn new(
        state: Entity<AppState>,
        section: String,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&state, |p, state, cx| {
            let grant = state
                .read(cx)
                .api
                .as_ref()
                .map(std::sync::Arc::downgrade)
                .unwrap_or_default();
            if !p.grant.ptr_eq(&grant) {
                p.grant = grant;
                p.options = Value::Null;
                p.replace(initial(), cx);
            }
        })
        .detach();
        let grant = state
            .read(cx)
            .api
            .as_ref()
            .map(std::sync::Arc::downgrade)
            .unwrap_or_default();
        let filters = section
            .strip_prefix("audit/")
            .filter(|id| !id.is_empty())
            .map_or_else(initial, |id| related("request_id", id.into()));
        let mut page = Self {
            state,
            section,
            focus: cx.focus_handle().tab_stop(true),
            list: cx.focus_handle().tab_stop(true),
            sheet_focus: cx.focus_handle(),
            sheet_return: Return::default(),
            scroll: ScrollHandle::new(),
            grant,
            busy: false,
            generation: 0,
            banner: None,
            form_error: None,
            filters,
            editor: None,
            options: Value::Null,
            options_failed: false,
            rows: vec![],
            cursor: None,
            focused: 0,
            details: None,
            anchors: Default::default(),
            menu: None,
            loaded: false,
        };
        page.load(false, cx);
        page
    }

    fn view(&self) -> &str {
        self.filters["view"].as_str()
    }

    fn replace(&mut self, q: Filters, cx: &mut Context<Self>) {
        self.filters = q;
        self.editor = None;
        self.details = None;
        self.focused = 0;
        self.load(false, cx)
    }

    /// The filters' sheet: the date range as date fields, the choices as lists.
    fn edit(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let today = crate::bills::dates::today();
        let since_day = self.filters.get("since").and_then(|s| day_of(s));
        let until_day = self.filters.get("until").and_then(|s| day_of(s));
        let since = cx.new(|cx| DateField::new("From", since_day, &today, w, cx));
        let until = cx.new(|cx| DateField::new("Through", until_day, &today, w, cx));
        let mut choices = Vec::new();
        if self.view() != "sessions" {
            for (key, label) in CHOICES {
                let mut opts = vec![Opt::new("", format!("All {}", plural_label(label)))];
                opts.extend(
                    render::options(&self.options, key)
                        .into_iter()
                        .map(|(v, l)| Opt::new(v, l)),
                );
                let value = self.filters.get(key).cloned().unwrap_or_default();
                choices.push((
                    key,
                    Choice::new(
                        opts,
                        &value,
                        key != "outcome" && key != "privacy",
                        w,
                        cx,
                        |_, _, _, cx| cx.notify(),
                    ),
                ));
            }
        }
        let ids = IDS
            .iter()
            .filter(|(k, _)| !(self.view() == "sessions" && *k == "request_id"))
            .map(|&(key, label)| {
                let value = self.filters.get(key).cloned().unwrap_or_default();
                (
                    key,
                    label,
                    cx.new(|cx| {
                        let mut i = InputState::new(w, cx);
                        i.set_value(value, w, cx);
                        i
                    }),
                )
            })
            .collect();
        self.sheet_return.remember(w, cx);
        since.update(cx, |d, cx| d.focus(w, cx));
        self.form_error = None;
        self.editor = Some(Editor {
            since,
            until,
            choices,
            ids,
            extra: self.filters.contains_key("extra"),
        });
        cx.notify();
    }

    fn close_editor(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.editor.take().is_some() {
            self.form_error = None;
            self.sheet_return.restore(&self.list, w, cx);
            cx.notify();
        }
    }

    fn apply(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = &self.editor else { return };
        let mut q = Filters::from([("view", self.view().to_string())]);
        for (key, field, end) in [
            ("since", &editor.since, false),
            ("until", &editor.until, true),
        ] {
            match field.read(cx).current(cx) {
                Ok(Some(day)) => {
                    if let Some(ts) = day_bounds(&day, end) {
                        q.insert(key, ts);
                    }
                }
                Ok(None) => {}
                Err(e) => {
                    self.form_error = Some(e);
                    cx.notify();
                    return;
                }
            }
        }
        for (key, choice) in &editor.choices {
            if let Some(v) = choice.value(cx).filter(|v| !v.is_empty()) {
                q.insert(key, v);
            }
        }
        for (key, _, input) in &editor.ids {
            let v = input.read(cx).value().trim().to_string();
            if !v.is_empty() {
                q.insert(key, v);
            }
        }
        if editor.extra {
            q.insert("extra", "true".into());
        }
        if let Err(message) = validate(&mut q) {
            self.form_error = Some(message.into());
            cx.notify();
            return;
        }
        self.sheet_return.restore(&self.list, w, cx);
        self.replace(q, cx)
    }

    fn fail(&mut self, e: NetError, cx: &mut Context<Self>) {
        let (sentence, details) = crate::kit::notice::error_sentence(&e);
        let words = match &e {
            NetError::Status(403, _) if !crate::kit::notice::must_sign_in_again(&e) => {
                "Only an administrator can read the audit log.".into()
            }
            NetError::Status(422, _) => {
                "Check the filters: the date range, and IDs written as the server gives them."
                    .into()
            }
            _ => sentence,
        };
        self.banner = Some((crate::kit::notice::Kind::Error, words, details));
        self.state.update(cx, |s, cx| s.request_failed(&e, cx))
    }

    fn load(&mut self, append: bool, cx: &mut Context<Self>) {
        self.generation += 1;
        let generation = self.generation;
        self.busy = false;
        self.banner = None;
        if !append {
            self.rows.clear();
            self.cursor = None;
            self.details = None;
            self.loaded = false;
            self.scroll.set_offset(Default::default());
        }
        cx.notify();
        let Some(api) = self.state.read(cx).api.clone() else {
            return;
        };
        self.busy = true;
        let url = path(&self.filters, self.cursor.as_deref(), None);
        let rx = crate::net::spawn(async move {
            let data = api.get_json::<Value>(&url).await?;
            let options = if append {
                None
            } else {
                Some(api.get_json::<Value>("/audit/options").await)
            };
            Ok::<_, NetError>((data, options))
        });
        cx.spawn(async move |this, cx| {
            let result = rx
                .recv()
                .await
                .unwrap_or_else(|e| Err(NetError::Other(e.to_string())));
            this.update(cx, |p, cx| {
                if generation != p.generation {
                    return;
                }
                p.busy = false;
                match result {
                    Ok((data, options)) => {
                        if let Some(result) = options {
                            p.options_failed = result.is_err();
                            p.options = result.unwrap_or_default();
                        }
                        p.rows.extend(list(&data["items"]).iter().cloned());
                        p.cursor = data["next_cursor"].as_str().map(str::to_string);
                        p.loaded = true;
                        p.focused = p.focused.min(p.rows.len().saturating_sub(1));
                    }
                    Err(e) => p.fail(e, cx),
                }
                cx.notify()
            })
            .ok();
        })
        .detach();
    }

    fn export(&mut self, format: &'static str, cx: &mut Context<Self>) {
        let Some(api) = self.state.read(cx).api.clone() else {
            return;
        };
        let url = path(&self.filters, None, Some(format));

        use super::export::{self, Outcome};
        self.busy = true;
        self.banner = None;
        let generation = self.generation;
        export::start(
            api,
            url,
            &format!("purser-audit.{format}"),
            cx,
            move |p| p.generation == generation,
            |p, outcome, cx| {
                p.busy = false;
                match outcome {
                    Outcome::Saved => {
                        p.banner = Some((
                            crate::kit::notice::Kind::Success,
                            "Audit export saved.".into(),
                            String::new(),
                        ))
                    }
                    Outcome::WriteFailed(msg) => {
                        p.banner = Some((crate::kit::notice::Kind::Error, msg, String::new()))
                    }
                    Outcome::RequestFailed(e) => p.fail(e, cx),
                    Outcome::Cancelled => {}
                }
            },
        );
    }

    // ---- rows -------------------------------------------------------------------------------------

    fn select(&mut self, ix: usize, cx: &mut Context<Self>) {
        self.focused = ix.min(self.rows.len().saturating_sub(1));
        if self.details.is_some() {
            self.details = Some(self.focused);
        }
        cx.notify();
    }

    fn entries(&self, r: &Value) -> Vec<crate::kit::menu::Item<Entry>> {
        use crate::kit::menu::Item;
        let mut items = Vec::new();
        if self.view() == "sessions" {
            items.push(Item::new(
                Entry::Session,
                "session",
                "View session activity",
            ));
        } else {
            items.push(Item::new(Entry::Details, "details", "Details"));
            if r["request_id"].is_string() {
                items.push(Item::new(Entry::Related, "related", "Related activity"));
            }
            if r["identity"]["token_id"].is_string() {
                items.push(Item::new(
                    Entry::Credential,
                    "credential",
                    "All activity for this credential",
                ));
            }
            if r["identity"]["kind"] == "api" {
                items.push(Item::new(Entry::Access, "access", "Manage access"));
            }
        }
        items.push(
            Item::new(Entry::Copy, "copy", "Copy").key(crate::commands::display_keys(
                crate::commands::spec(crate::commands::CommandId::CopyRows).keys,
            )),
        );
        items
    }

    fn open_menu(
        &mut self,
        ix: usize,
        at: Option<crate::kit::menu::At>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(r) = self.rows.get(ix).cloned() else {
            return;
        };
        self.focused = ix;
        let at = at.unwrap_or_else(|| self.anchors.below(ix, Default::default()));
        let name = render::row_cells(self.view(), &r, crate::agent::time::now()).join(", ");
        let menu = crate::kit::menu::Menu::open(self.entries(&r), at, w, cx)
            .named("row-menu", format!("More actions for {name}"));
        self.menu = Some((ix, menu));
        cx.notify();
    }

    fn close_menu(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some((_, m)) = self.menu.take() {
            m.close(&self.list, w, cx);
            cx.notify();
        }
    }

    fn choose(&mut self, entry: Entry, w: &mut Window, cx: &mut Context<Self>) {
        let Some(ix) = self.menu.as_ref().map(|(ix, _)| *ix) else {
            return;
        };
        self.close_menu(w, cx);
        self.act(ix, entry, w, cx);
    }

    fn act(&mut self, ix: usize, entry: Entry, w: &mut Window, cx: &mut Context<Self>) {
        let Some(r) = self.rows.get(ix).cloned() else {
            return;
        };
        match entry {
            Entry::Details => {
                self.sheet_return.remember(w, cx);
                self.details = Some(ix);
                w.focus(&self.sheet_focus, cx);
            }
            Entry::Session => self.replace(session(&r), cx),
            Entry::Related => {
                if let Some(id) = r["request_id"].as_str() {
                    self.replace(related("request_id", id.into()), cx)
                }
            }
            Entry::Credential => {
                if let Some(id) = r["identity"]["token_id"].as_str() {
                    self.replace(related("actor_token_id", id.into()), cx)
                }
            }
            Entry::Access => crate::shell::navigate(
                Route::Settings {
                    section: "agents".into(),
                },
                w,
                cx,
            ),
            Entry::Copy => cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                render::row_cells(self.view(), &r, crate::agent::time::now()).join("\t"),
            )),
        }
        cx.notify();
    }

    fn open_focused(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let entry = if self.view() == "sessions" {
            Entry::Session
        } else {
            Entry::Details
        };
        self.act(self.focused, entry, w, cx);
    }

    fn close_details(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.details.take().is_some() {
            self.sheet_return.restore(&self.list, w, cx);
            cx.notify();
        }
    }
}

/// "Integrator" → "integrators", for "All integrators".
fn plural_label(label: &str) -> String {
    match label {
        "Privacy use" => "calls".into(),
        "Data type" => "data types".into(),
        other => format!("{}s", other.to_lowercase()),
    }
}

impl Focusable for AuditPage {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Page for AuditPage {
    fn route(&self) -> Route {
        Route::Settings {
            section: self.section.clone(),
        }
    }

    // No main action: the Settings layout draws the section's header (L102).
    fn draws_header(&self) -> bool {
        false
    }

    fn anchor(&self, _: &Window, _: &App) -> Option<Anchor> {
        Some(Anchor::page(&self.route()))
    }

    fn commands(&self) -> &'static [crate::commands::CommandId] {
        use crate::commands::CommandId as C;
        &[C::OpenMenu, C::CopyRows]
    }

    fn hints(&self) -> &'static [crate::commands::CommandId] {
        use crate::commands::CommandId as C;
        &[C::SelectNext, C::OpenItem, C::OpenMenu]
    }

    fn save_view(&self, _: &Window, _: &App) -> Option<ViewState> {
        Some(ViewState::new(AuditView {
            filters: self.filters.clone(),
            focused: self.focused,
        }))
    }

    fn restore_view(&mut self, view: ViewState, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(v) = view.take::<AuditView>() {
            self.focused = v.focused;
            if v.filters != self.filters {
                self.filters = v.filters;
                self.load(false, cx);
            }
            cx.notify();
        }
    }
}
