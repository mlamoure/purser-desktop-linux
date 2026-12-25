//! Events, Ask me before and the Agent Purser UI integration (Settings → Agents & API; the web's
//! `pages/settings/Events.tsx`, `EventSubscriptions.tsx`, `AdminWebhooks.tsx`, `AskBefore.tsx`,
//! `AgentUiIntegration.tsx`).
//!
//! Only Purser contacts a receiver. Webhook drafts, delivery answers and credential fields never
//! go to the logs, the report or the agent panel; a refused save shows the app's sentence, never
//! the server's text (a validation answer can echo the rejected credential).
mod model;
mod render;
mod replay;

use crate::{
    kit::{field::Choice, sheet::Return},
    nav::Route,
    net::NetError,
    pages::{Page, ViewState},
    shell::{agent_panel::Anchor, state::AppState},
};
use gpui::{App, Context, Entity, FocusHandle, Focusable, ScrollHandle, Window, prelude::*};
use gpui_component::input::{InputState, TextareaState};
use model::{Fields, Flags, list, path_id, text};
use reqwest::Method;
use serde_json::{Value, json};
use std::collections::BTreeSet;

const EVENTS: &str = "agents/events";
const ASK: &str = "agents/ask-before";
const UI: &str = "agents/ui-integration";
const REQUESTS: &str = "/events/callback-requests?include_dismissed=true";
const SUBS: &str = "/events/subscriptions?include_ended=true";
const HOOKS: &str = "/webhooks";
const TYPES: &str = "/webhooks/event-types";
const CONFIG: &str = "/config";
const INTEGRATION: &str = "/config/agent-ui";

/// One field of a form: its key, label, help and input.
struct Input {
    key: &'static str,
    label: &'static str,
    help: Option<&'static str>,
    secret: bool,
    input: Entity<InputState>,
}

/// The webhook form, or the allowed origins.
struct Editor {
    kind: Kind,
    inputs: Vec<Input>,
    flags: Flags,
    events: BTreeSet<String>,
    direction: &'static str,
    origins: Option<Entity<TextareaState>>,
}

#[derive(Clone)]
enum Kind {
    Origins,
    Hook { original: Value, openclaw: bool },
}

impl Editor {
    fn values(&self, cx: &App) -> Fields {
        let mut fields: Fields = self
            .inputs
            .iter()
            .map(|f| (f.key, f.input.read(cx).value().to_string()))
            .collect();
        fields.insert("direction", self.direction.to_string());
        fields
    }

    fn value(&self, key: &str, cx: &App) -> String {
        self.inputs
            .iter()
            .find(|f| f.key == key)
            .map(|f| f.input.read(cx).value().to_string())
            .unwrap_or_default()
    }
}

/// A write to send, and what it is called in a confirmation.
#[derive(Clone)]
struct Request {
    method: Method,
    path: String,
    body: Option<Value>,
    then: Then,
}

/// What a write's success says.
#[derive(Clone)]
enum Then {
    Saved(&'static str),
    Test(String),
    Cycle,
    Deliveries(String),
}

/// A question before an action (End a subscription, Run the delivery cycle).
#[derive(Clone)]
struct Pending {
    words: String,
    action: &'static str,
    destructive: bool,
    request: Request,
}

/// The Agent Purser UI integration's form, inline on its page.
struct Integration {
    enabled: bool,
    name: Entity<InputState>,
    material: bool,
    icon: Entity<InputState>,
    days: Entity<InputState>,
}

/// Which list the keys act on, and its focused row.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum ListId {
    Requests,
    Subs,
    Hooks,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Entry {
    Allow,
    Dismiss,
    End,
    Edit,
    Test,
    Deliveries,
    Toggle,
    Copy,
}

struct EventsView {
    focused: [usize; 3],
    dismissed_open: bool,
}

pub struct EventsPage {
    state: Entity<AppState>,
    section: String,
    focus: FocusHandle,
    lists: [FocusHandle; 3],
    focused: [usize; 3],
    anchors: [crate::pages::access::rows::Anchors; 3],
    sheet_focus: FocusHandle,
    sheet_return: Return,
    confirm_cancel: FocusHandle,
    scroll: ScrollHandle,
    snapshot: Option<Value>,
    admin: bool,
    grant: std::sync::Weak<crate::grant::Grant>,
    loading: bool,
    busy: bool,
    generation: u64,
    banner: Option<(crate::kit::notice::Kind, String, String)>,
    form_error: Option<String>,
    ask: Option<Choice>,
    ask_saved: bool,
    integration: Option<Integration>,
    integration_saved: bool,
    integration_error: Option<String>,
    editor: Option<Editor>,
    confirm: Option<Pending>,
    menu: Option<(ListId, usize, crate::kit::menu::Menu<Entry>)>,
    deliveries: Option<(String, Value)>,
    dismissed_open: bool,
    replay: Option<replay::Replay>,
}

/// A refusal in the app's words: never the server's text, which can echo a credential.
fn error_text(e: &NetError) -> String {
    match e {
        NetError::Status(403, _) if !crate::kit::notice::must_sign_in_again(e) => {
            "Your account does not have permission for this. Ask an administrator.".into()
        }
        NetError::Status(409, _) => {
            "Something changed in the meantime. Reload and try again.".into()
        }
        NetError::Status(422, _) => {
            "Purser could not accept these settings. Check the values and try again.".into()
        }
        other => crate::kit::notice::error_sentence(other).0,
    }
}

impl EventsPage {
    pub fn new(
        state: Entity<AppState>,
        section: String,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&state, |this, state, cx| {
            let grant = state
                .read(cx)
                .api
                .as_ref()
                .map(std::sync::Arc::downgrade)
                .unwrap_or_default();
            if !this.grant.ptr_eq(&grant) {
                this.grant = grant;
                this.banner = None;
                this.load(cx)
            }
        })
        .detach();
        let grant = state
            .read(cx)
            .api
            .as_ref()
            .map(std::sync::Arc::downgrade)
            .unwrap_or_default();
        let mut page = Self {
            state,
            section,
            focus: cx.focus_handle().tab_stop(true),
            lists: [
                cx.focus_handle().tab_stop(true),
                cx.focus_handle().tab_stop(true),
                cx.focus_handle().tab_stop(true),
            ],
            focused: [0; 3],
            anchors: Default::default(),
            sheet_focus: cx.focus_handle(),
            sheet_return: Return::default(),
            confirm_cancel: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            grant,
            admin: false,
            loading: false,
            busy: false,
            generation: 0,
            snapshot: None,
            banner: None,
            form_error: None,
            ask: None,
            ask_saved: false,
            integration: None,
            integration_saved: false,
            integration_error: None,
            editor: None,
            confirm: None,
            menu: None,
            deliveries: None,
            dismissed_open: false,
            replay: None,
        };
        page.load(cx);
        page
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        self.generation += 1;
        let generation = self.generation;
        cx.notify();
        let Some(api) = self.state.read(cx).api.clone() else {
            self.loading = false;
            return;
        };
        self.loading = true;
        let section = self.section.clone();
        let rx = crate::net::spawn(async move {
            let me = api.get_json::<Value>("/auth/me").await?;
            let admin = list(&me["scopes"]).iter().any(|v| v == "admin");
            let paths: &[&str] = match section.as_str() {
                UI => &[INTEGRATION, "/agent-requests/summary"],
                ASK if admin => &[CONFIG],
                EVENTS if admin => &[CONFIG, REQUESTS, SUBS, HOOKS, TYPES],
                _ => &[],
            };
            let mut data = json!({});
            for &path in paths {
                let value = api.get_json::<Value>(path).await;
                let value = match (path, value) {
                    // The summary only adds "last heard from": its failure leaves the form.
                    ("/agent-requests/summary", Err(_)) => Value::Null,
                    (_, v) => v?,
                };
                // The full config also holds unrelated settings: keep just these two.
                data[path] = if path == CONFIG {
                    json!({"ask_before":value["values"]["ask_before"],"event_callback_origins":value["values"]["event_callback_origins"]})
                } else {
                    value
                };
            }
            Ok::<_, NetError>((admin, data))
        });
        cx.spawn(async move |this, cx| {
            let result = rx
                .recv()
                .await
                .unwrap_or_else(|e| Err(NetError::Other(e.to_string())));
            this.update(cx, |this, cx| {
                if this.generation != generation {
                    return;
                }
                this.loading = false;
                match result {
                    Ok((admin, data)) => {
                        this.admin = admin;
                        this.snapshot = Some(data);
                        this.ask = None;
                        this.integration = None;
                        for (i, n) in this.lengths().into_iter().enumerate() {
                            this.focused[i] = this.focused[i].min(n.saturating_sub(1));
                        }
                    }
                    Err(e) => this.failure(e, cx),
                }
                cx.notify()
            })
            .ok();
        })
        .detach();
    }

    fn failure(&mut self, e: NetError, cx: &mut Context<Self>) {
        let (_, details) = crate::kit::notice::error_sentence(&e);
        // Details only for a read: a write's answer can echo what was sent.
        self.banner = Some((crate::kit::notice::Kind::Error, error_text(&e), details));
        self.state.update(cx, |s, cx| s.request_failed(&e, cx))
    }

    fn data(&self, path: &str) -> &Value {
        self.snapshot
            .as_ref()
            .map(|d| &d[path])
            .unwrap_or(&Value::Null)
    }

    fn pending_requests(&self) -> Vec<&Value> {
        list(self.data(REQUESTS))
            .iter()
            .filter(|r| r["status"] == "pending")
            .collect()
    }

    fn dismissed_requests(&self) -> Vec<&Value> {
        list(self.data(REQUESTS))
            .iter()
            .filter(|r| r["status"] != "pending")
            .collect()
    }

    /// The requests the Requests table shows: those waiting, then the dismissed ones while
    /// their disclosure is open.
    fn request_rows(&self) -> Vec<&Value> {
        let mut rows = self.pending_requests();
        if self.dismissed_open {
            rows.extend(self.dismissed_requests());
        }
        rows
    }

    fn lengths(&self) -> [usize; 3] {
        [
            self.request_rows().len(),
            list(self.data(SUBS)).len(),
            list(self.data(HOOKS)).len(),
        ]
    }

    fn row(&self, id: ListId, ix: usize) -> Option<Value> {
        match id {
            ListId::Requests => self.request_rows().get(ix).map(|v| (*v).clone()),
            ListId::Subs => list(self.data(SUBS)).get(ix).cloned(),
            ListId::Hooks => list(self.data(HOOKS)).get(ix).cloned(),
        }
    }

    // ---- forms ----------------------------------------------------------------------------------

    /// One field of the webhook form: its key, words, help, value and example.
    #[allow(clippy::too_many_arguments)]
    fn field(
        editor: &mut Editor,
        key: &'static str,
        label: &'static str,
        help: Option<&'static str>,
        value: &str,
        placeholder: &str,
        w: &mut Window,
        cx: &mut Context<EventsPage>,
    ) {
        let secret = matches!(key, "token" | "secret" | "header");
        let value = if secret {
            String::new()
        } else {
            value.to_string()
        };
        let placeholder = placeholder.to_string();
        let input = cx.new(|cx| {
            let mut i = InputState::new(w, cx)
                .masked(secret)
                .placeholder(placeholder);
            i.set_value(value, w, cx);
            i
        });
        editor.inputs.push(Input {
            key,
            label,
            help,
            secret,
            input,
        });
    }

    fn edit(&mut self, kind: Kind, w: &mut Window, cx: &mut Context<Self>) {
        if !self.admin {
            return;
        }
        self.close_menu(w, cx);
        self.banner = None;
        let mut editor = Editor {
            kind: kind.clone(),
            inputs: vec![],
            flags: Flags::new(),
            events: BTreeSet::new(),
            direction: "",
            origins: None,
        };
        match kind {
            Kind::Origins => {
                let text =
                    model::words(&self.data(CONFIG)["event_callback_origins"]).replace(", ", "\n");
                editor.origins = Some(cx.new(|cx| {
                    let mut s = TextareaState::new(w, cx)
                        .auto_grow(3, 8)
                        .placeholder("https://agent-gateway.example.com");
                    s.set_value(text, w, cx);
                    s
                }));
            }
            Kind::Hook { original, openclaw } => {
                let v = original;
                if v["include_corrections"] == true {
                    editor.flags.insert("corrections");
                }
                if !openclaw && (v.is_null() || list(&v["event_types"]).iter().any(|k| k == "*")) {
                    editor.flags.insert("all");
                }
                editor.events = list(&v["event_types"])
                    .iter()
                    .filter_map(Value::as_str)
                    .filter(|k| *k != "*")
                    .map(String::from)
                    .collect();
                let filters = &v["filters"];
                editor.direction = match text(filters, "direction") {
                    "in" => "in",
                    "out" => "out",
                    _ => "",
                };
                let editing = v["id"].is_string();
                let f = Self::field;
                if openclaw {
                    f(
                        &mut editor,
                        "url",
                        "Gateway address",
                        Some(
                            "Purser posts to its agent hook, /hooks/agent. Turn hooks on in OpenClaw first.",
                        ),
                        text(&v, "url"),
                        "https://openclaw.example.com",
                        w,
                        cx,
                    );
                    f(
                        &mut editor,
                        "token",
                        "Hook token",
                        Some(if editing {
                            "Stored encrypted and never shown. Leave empty to keep it."
                        } else {
                            "OpenClaw's hooks.token: anyone holding it can start agent turns, so use one for nothing else."
                        }),
                        "",
                        "",
                        w,
                        cx,
                    );
                    let o = &v["openclaw"];
                    f(
                        &mut editor,
                        "agent_id",
                        "Agent",
                        None,
                        text(o, "agent_id"),
                        "my-agent",
                        w,
                        cx,
                    );
                    f(
                        &mut editor,
                        "instruction",
                        "Instruction",
                        None,
                        text(o, "instruction"),
                        "Tell me the amount and date.",
                        w,
                        cx,
                    );
                    f(
                        &mut editor,
                        "channel",
                        "Deliver to channel",
                        Some("With a recipient: where OpenClaw sends the agent's answer."),
                        text(o, "channel"),
                        "",
                        w,
                        cx,
                    );
                    f(
                        &mut editor,
                        "to",
                        "Recipient",
                        None,
                        text(o, "to"),
                        "",
                        w,
                        cx,
                    );
                } else {
                    f(
                        &mut editor,
                        "url",
                        "Address",
                        None,
                        text(&v, "url"),
                        "https://receiver.example.com/hook",
                        w,
                        cx,
                    );
                    f(
                        &mut editor,
                        "secret",
                        "Signing secret",
                        Some(if editing && v["has_secret"] == true {
                            "Stored encrypted and never shown. Leave empty to keep it."
                        } else {
                            "Signs each body (X-Purser-Signature, HMAC-SHA256)."
                        }),
                        "",
                        "",
                        w,
                        cx,
                    );
                    f(
                        &mut editor,
                        "header_name",
                        "Header name",
                        None,
                        v["auth_header_name"].as_str().unwrap_or("Authorization"),
                        "Authorization",
                        w,
                        cx,
                    );
                    f(
                        &mut editor,
                        "header",
                        "Header value",
                        Some(if editing && v["has_auth_header"] == true {
                            "Stored encrypted and never shown. Leave empty to keep it."
                        } else {
                            "Sent with every delivery, for a receiver that checks a token (Bearer ...)."
                        }),
                        "",
                        "",
                        w,
                        cx,
                    );
                }
                f(
                    &mut editor,
                    "account",
                    "Account",
                    None,
                    text(filters, "account"),
                    "assets.checking",
                    w,
                    cx,
                );
                f(
                    &mut editor,
                    "category",
                    "Category",
                    None,
                    text(filters, "category"),
                    "expenses.dining",
                    w,
                    cx,
                );
                f(
                    &mut editor,
                    "min_amount",
                    "At least",
                    None,
                    text(filters, "min_amount"),
                    "100.00",
                    w,
                    cx,
                );
                f(
                    &mut editor,
                    "max_amount",
                    "At most",
                    None,
                    text(filters, "max_amount"),
                    "",
                    w,
                    cx,
                );
                f(
                    &mut editor,
                    "text",
                    "Payee or description contains",
                    Some("Any of these, separated by commas."),
                    &model::words(&filters["text"]),
                    "refund, payroll",
                    w,
                    cx,
                );
            }
        }
        self.sheet_return.remember(w, cx);
        if let Some(first) = editor.inputs.first() {
            w.focus(&first.input.focus_handle(cx), cx);
        } else if let Some(o) = &editor.origins {
            w.focus(&o.focus_handle(cx), cx);
        }
        self.form_error = None;
        self.editor = Some(editor);
        cx.notify();
    }

    fn close_editor(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.editor.take().is_some() {
            self.form_error = None;
            self.sheet_return.restore(&self.focus, w, cx);
            cx.notify();
        }
    }

    fn draft(&self, cx: &App) -> Result<Request, String> {
        let editor = self.editor.as_ref().ok_or("Open a form first.")?;
        match &editor.kind {
            Kind::Origins => {
                let text = editor
                    .origins
                    .as_ref()
                    .map(|o| o.read(cx).value().to_string())
                    .unwrap_or_default();
                Ok(Request {
                    method: Method::PUT,
                    path: CONFIG.into(),
                    body: Some(model::origins(&text)?),
                    then: Then::Saved("Origins saved."),
                })
            }
            Kind::Hook { original, openclaw } => {
                let body = model::hook(
                    original,
                    *openclaw,
                    &editor.values(cx),
                    &editor.flags,
                    &editor.events,
                )?;
                let editing = original["id"].is_string();
                Ok(Request {
                    method: if editing { Method::PATCH } else { Method::POST },
                    path: if editing {
                        format!("/webhooks/{}", path_id(original))
                    } else {
                        HOOKS.into()
                    },
                    body: Some(body),
                    then: Then::Saved(if editing {
                        "Webhook saved."
                    } else {
                        "Webhook added."
                    }),
                })
            }
        }
    }

    fn save_editor(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        match self.draft(cx) {
            Ok(req) => self.run(req, cx),
            Err(e) => {
                self.form_error = Some(e);
                cx.notify();
            }
        }
        let _ = w;
    }

    fn run(&mut self, req: Request, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Some(api) = self.state.read(cx).api.clone() else {
            return;
        };
        self.form_error = None;
        self.busy = true;
        let generation = self.generation;
        let then = req.then.clone();
        let rx = crate::net::spawn(async move {
            api.send_json(req.method, &req.path, req.body.as_ref())
                .await
        });
        cx.spawn(async move |this, cx| {
            let result = rx
                .recv()
                .await
                .unwrap_or_else(|e| Err(NetError::Other(e.to_string())));
            this.update(cx, |this, cx| {
                this.busy = false;
                if generation != this.generation {
                    return;
                }
                match result {
                    Ok(value) => {
                        let success = |words: String| {
                            (crate::kit::notice::Kind::Success, words, String::new())
                        };
                        match then {
                            Then::Test(to) => {
                                let words = model::test_words(&value);
                                let kind = if value["delivered"] == true {
                                    crate::kit::notice::Kind::Success
                                } else {
                                    crate::kit::notice::Kind::Warning
                                };
                                this.banner = Some((kind, format!("{to}: {words}"), String::new()));
                            }
                            Then::Cycle => {
                                this.banner = Some(success(model::cycle_words(&value)));
                                this.load(cx);
                            }
                            Then::Deliveries(to) => this.deliveries = Some((to, value)),
                            Then::Saved(words) => {
                                this.editor = None;
                                crate::reads::refresh(INTEGRATION, cx);
                                crate::reads::refresh(CONFIG, cx);
                                this.banner = Some(success(words.into()));
                                this.load(cx);
                            }
                        }
                    }
                    Err(e) => {
                        if this.editor.is_some() {
                            this.form_error = Some(error_text(&e));
                            this.state.update(cx, |s, cx| s.request_failed(&e, cx));
                        } else {
                            this.banner = Some((
                                crate::kit::notice::Kind::Error,
                                error_text(&e),
                                String::new(),
                            ));
                            this.state.update(cx, |s, cx| s.request_failed(&e, cx));
                        }
                    }
                }
                cx.notify()
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    // ---- rows -------------------------------------------------------------------------------------

    fn select(&mut self, id: ListId, ix: usize, cx: &mut Context<Self>) {
        let n = self.lengths()[id as usize];
        self.focused[id as usize] = ix.min(n.saturating_sub(1));
        cx.notify();
    }

    fn entries(&self, id: ListId, v: &Value) -> Vec<crate::kit::menu::Item<Entry>> {
        use crate::kit::menu::Item;
        let copy = Item::new(Entry::Copy, "copy", "Copy").key(crate::commands::display_keys(
            crate::commands::spec(crate::commands::CommandId::CopyRows).keys,
        ));
        match id {
            ListId::Requests => {
                let mut items = vec![Item::new(Entry::Allow, "allow", "Allow")];
                if v["status"] == "pending" {
                    items.push(Item::new(Entry::Dismiss, "dismiss", "Dismiss"));
                }
                items.push(copy);
                items
            }
            ListId::Subs => {
                let mut items = vec![copy];
                if v["status"] == "active" || v["status"].is_null() {
                    items.push(Item::new(Entry::End, "end", "End subscription…").destructive());
                }
                items
            }
            ListId::Hooks => vec![
                Item::new(Entry::Edit, "edit", "Edit…").key(crate::commands::display_keys(
                    crate::commands::spec(crate::commands::CommandId::EditItem).keys,
                )),
                Item::new(Entry::Test, "test", "Send test"),
                Item::new(Entry::Deliveries, "deliveries", "Show deliveries"),
                Item::new(
                    Entry::Toggle,
                    "toggle",
                    if v["active"] == true {
                        "Turn off"
                    } else {
                        "Turn on"
                    },
                ),
                copy,
            ],
        }
    }

    fn open_menu(
        &mut self,
        id: ListId,
        ix: usize,
        at: Option<crate::kit::menu::At>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(v) = self.row(id, ix) else { return };
        self.focused[id as usize] = ix;
        let at = at.unwrap_or_else(|| self.anchors[id as usize].below(ix, Default::default()));
        let name = model::row_name(id, &v);
        let menu = crate::kit::menu::Menu::open(self.entries(id, &v), at, w, cx)
            .named("row-menu", format!("More actions for {name}"));
        self.menu = Some((id, ix, menu));
        cx.notify();
    }

    fn close_menu(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some((id, _, m)) = self.menu.take() {
            m.close(&self.lists[id as usize], w, cx);
            cx.notify();
        }
    }

    fn choose(&mut self, entry: Entry, w: &mut Window, cx: &mut Context<Self>) {
        let Some((id, ix)) = self.menu.as_ref().map(|(id, ix, _)| (*id, *ix)) else {
            return;
        };
        self.close_menu(w, cx);
        self.act(id, ix, entry, w, cx);
    }

    fn act(&mut self, id: ListId, ix: usize, entry: Entry, w: &mut Window, cx: &mut Context<Self>) {
        let Some(v) = self.row(id, ix) else { return };
        let req = |method, path: String, body, then| Request {
            method,
            path,
            body,
            then,
        };
        match entry {
            Entry::Copy => {
                cx.write_to_clipboard(gpui::ClipboardItem::new_string(model::row_text(id, &v)));
            }
            Entry::Allow => self.run(
                req(
                    Method::POST,
                    format!("/events/callback-requests/{}/approve", path_id(&v)),
                    None,
                    Then::Saved("Allowed. The agent subscribes again."),
                ),
                cx,
            ),
            Entry::Dismiss => self.run(
                req(
                    Method::DELETE,
                    format!("/events/callback-requests/{}", path_id(&v)),
                    None,
                    Then::Saved("Dismissed. It stays under Dismissed and can still be allowed."),
                ),
                cx,
            ),
            Entry::End => {
                self.confirm = Some(Pending {
                    words: format!(
                        "End {}'s subscription to {}? Its receiver is told it ended.",
                        text(&v, "token_name"),
                        text(&v, "event")
                    ),
                    action: "End subscription",
                    destructive: true,
                    request: req(
                        Method::DELETE,
                        format!("/events/subscriptions/{}", path_id(&v)),
                        None,
                        Then::Saved("Subscription ended."),
                    ),
                });
                w.focus(&self.confirm_cancel, cx);
            }
            Entry::Edit => {
                let openclaw = v["kind"] == "openclaw";
                self.edit(
                    Kind::Hook {
                        original: v,
                        openclaw,
                    },
                    w,
                    cx,
                )
            }
            Entry::Test => {
                let to = model::destination(&v);
                self.run(
                    req(
                        Method::POST,
                        format!("/webhooks/{}/test", path_id(&v)),
                        None,
                        Then::Test(to),
                    ),
                    cx,
                )
            }
            Entry::Deliveries => {
                let to = text(&v, "url").to_string();
                self.run(
                    req(
                        Method::GET,
                        format!("/webhooks/{}/deliveries", path_id(&v)),
                        None,
                        Then::Deliveries(to),
                    ),
                    cx,
                )
            }
            Entry::Toggle => {
                let active = v["active"] == true;
                self.run(
                    req(
                        if active {
                            Method::DELETE
                        } else {
                            Method::PATCH
                        },
                        format!("/webhooks/{}", path_id(&v)),
                        (!active).then(|| json!({"active": true})),
                        Then::Saved(if active {
                            "Webhook turned off."
                        } else {
                            "Webhook turned on."
                        }),
                    ),
                    cx,
                )
            }
        }
        cx.notify();
    }

    fn answered(&mut self, yes: bool, w: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.confirm.take() else { return };
        w.focus(&self.focus, cx);
        if yes {
            self.run(p.request, cx);
        }
        cx.notify();
    }

    fn cycle(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.confirm = Some(Pending {
            words: "Check for late bills and send pending events to all configured receivers now?"
                .into(),
            action: "Run delivery cycle",
            destructive: false,
            request: Request {
                method: Method::POST,
                path: "/webhooks/deliver".into(),
                body: None,
                then: Then::Cycle,
            },
        });
        w.focus(&self.confirm_cancel, cx);
        cx.notify();
    }

    // ---- Ask before and the UI integration ------------------------------------------------------

    fn save_ask(&mut self, cx: &mut Context<Self>) {
        let Some(choice) = self.ask.as_ref().and_then(|c| c.value(cx)) else {
            return;
        };
        self.ask_saved = false;
        let Some(api) = self.state.read(cx).api.clone() else {
            return;
        };
        self.busy = true;
        let rx = crate::net::spawn(async move {
            api.send_json(Method::PUT, CONFIG, Some(&json!({"ask_before": choice})))
                .await
        });
        cx.spawn(async move |this, cx| {
            let result = rx
                .recv()
                .await
                .unwrap_or_else(|e| Err(NetError::Other(e.to_string())));
            this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok(_) => {
                        this.ask_saved = true;
                        crate::reads::refresh(CONFIG, cx);
                    }
                    Err(e) => this.failure(e, cx),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn save_integration(&mut self, cx: &mut Context<Self>) {
        let Some(f) = &self.integration else { return };
        let fields = Fields::from([
            ("name", f.name.read(cx).value().to_string()),
            (
                "icon",
                if f.material {
                    f.icon.read(cx).value().to_string()
                } else {
                    String::new()
                },
            ),
            ("days", f.days.read(cx).value().to_string()),
        ]);
        let changes = match model::integration(&fields, f.enabled, self.data(INTEGRATION)) {
            Ok(c) => c,
            Err(e) => {
                self.integration_error = Some(e);
                self.integration_saved = false;
                cx.notify();
                return;
            }
        };
        let Some(api) = self.state.read(cx).api.clone() else {
            return;
        };
        self.integration_error = None;
        self.integration_saved = false;
        self.busy = true;
        let rx =
            crate::net::spawn(
                async move { api.send_json(Method::PUT, CONFIG, Some(&changes)).await },
            );
        cx.spawn(async move |this, cx| {
            let result = rx
                .recv()
                .await
                .unwrap_or_else(|e| Err(NetError::Other(e.to_string())));
            this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok(_) => {
                        this.integration_saved = true;
                        crate::reads::refresh(INTEGRATION, cx);
                        this.load(cx);
                    }
                    Err(e) => {
                        this.integration_error = Some(error_text(&e));
                        this.state.update(cx, |s, cx| s.request_failed(&e, cx));
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }
}

impl Focusable for EventsPage {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Page for EventsPage {
    fn route(&self) -> Route {
        Route::Settings {
            section: self.section.clone(),
        }
    }

    fn draws_header(&self) -> bool {
        self.section == EVENTS && self.admin
    }

    fn anchor(&self, _: &Window, _: &App) -> Option<Anchor> {
        Some(Anchor::page(&self.route()))
    }

    fn commands(&self) -> &'static [crate::commands::CommandId] {
        use crate::commands::CommandId as C;
        if self.section == EVENTS && self.admin {
            &[C::AddItem, C::OpenMenu, C::CopyRows]
        } else {
            &[]
        }
    }

    fn add_label(&self) -> Option<&'static str> {
        (self.section == EVENTS && self.admin).then_some("Add webhook")
    }

    fn run_command(
        &mut self,
        id: crate::commands::CommandId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if id == crate::commands::CommandId::AddItem && self.add_label().is_some() {
            self.edit(
                Kind::Hook {
                    original: Value::Null,
                    openclaw: false,
                },
                window,
                cx,
            );
            return true;
        }
        false
    }

    fn hints(&self) -> &'static [crate::commands::CommandId] {
        use crate::commands::CommandId as C;
        if self.section == EVENTS {
            &[C::SelectNext, C::OpenItem]
        } else {
            &[]
        }
    }

    fn save_view(&self, _: &Window, _: &App) -> Option<ViewState> {
        Some(ViewState::new(EventsView {
            focused: self.focused,
            dismissed_open: self.dismissed_open,
        }))
    }

    fn restore_view(&mut self, view: ViewState, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(v) = view.take::<EventsView>() {
            self.focused = v.focused;
            self.dismissed_open = v.dismissed_open;
            cx.notify();
        }
    }
}
