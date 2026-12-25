//! Needs attention (issue #10): the type chips by level, the Account and Suggestion order
//! selects, one card per type with its items and every decision the web page offers.
//!
//! The page is a GPUI view over [`Model`] (`attention/model`), which holds the state and decides
//! what each action does; this file draws its cards and runs its effects.
//!
//! **Keyboard** (L4, L33): the cards are one list. `j`/`k` (and the arrows, Home, End) move
//! between the type headings and the items; `1`–`9` press the focused card's buttons in order
//! (the numbers show beside them); Enter opens the item where the app has it (an account's
//! register, Bills & income); `a`, `c` and `p` ask the agent about the focused item. A button that
//! opens a panel (Find payment, Change expected date, Link as transfer…, Review…) moves the
//! focus into it: there `j`/`k` move between its choices, Enter takes one, the numbers press its
//! buttons, Tab reaches its fields and Esc closes it. **Pointer:** every button, chip, choice and
//! checkbox is clickable, and a click on a card focuses it.
//!
//! **Live:** the page subscribes to the reads it shows (`/live`); a write the person makes here
//! reads them again at once. The sidebar's count follows the unfiltered summary.

use crate::agent::api::ApiAnchor;
use crate::appearance::{hsla, tokens};
use crate::attention::model::{
    Act, ActId, AnchorOf, Card, CardKind, Chip, Effect, Model, OfferKey, OfferView, PanelView,
    ReadKey, Sort, Style, Then, Tone,
};
use crate::attention::{Backend, synthetic};
use crate::commands::{
    CommandId, Dismiss, ItemAction, LIST, OpenItem, SelectFirst, SelectLast, SelectNext, SelectPrev,
};
use crate::kit::page_header::PageHeader;
use crate::live::{self, LiveEvent};
use crate::nav::Route;
use crate::pages::Page;
use crate::pages::bank_text_offer::{OfferEvent, OfferField};
use crate::report;
use crate::shell::state::AppState;
use crate::shell::{
    self,
    agent_panel::{self, Anchor, AskKind},
};
use crate::ui;
use gpui::{
    App, Context, Entity, FocusHandle, Focusable, IntoElement, Render, Role, ScrollHandle,
    SharedString, Window, div, prelude::*, px,
};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::checkbox::Checkbox;
use gpui_component::input::{Input, InputEvent, InputState};
use gpui_component::searchable_list::SearchableListItem;
use gpui_component::select::{Select, SelectEvent, SelectState};
use gpui_component::{Disableable as _, IndexPath, Selectable as _, Sizable as _, Size};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

/// One choice of the Account filter: its id is the value, its name the title.
#[derive(Clone, Debug, PartialEq)]
pub struct AccountChoice {
    pub id: String,
    pub name: SharedString,
}

impl SearchableListItem for AccountChoice {
    type Value = String;
    fn title(&self) -> SharedString {
        self.name.clone()
    }
    fn value(&self) -> &String {
        &self.id
    }
}

/// A read's path and query.
type Request = (String, Vec<(String, String)>);

mod editor;

pub struct AttentionPage {
    editor: Option<editor::Editor>,
    /// Where the focus goes back to when the editor's sheet closes.
    edit_return: crate::kit::sheet::Return,
    state: Entity<AppState>,
    focus: FocusHandle,
    panel_focus: FocusHandle,
    model: Model,
    backend: Option<Backend>,
    /// The focused card, by key (so it stays on its card when the list changes).
    selected: Option<String>,
    scroll: ScrollHandle,
    live: HashMap<ReadKey, (Request, live::Subscription)>,
    account_select: Entity<SelectState<Vec<AccountChoice>>>,
    sort_select: Entity<SelectState<Vec<SharedString>>>,
    accounts_shown: Vec<String>,
    fields: HashMap<&'static str, Entity<InputState>>,
    /// The bank texts offered on the cards.
    offers: HashMap<OfferKey, Entity<OfferField>>,
    fields_for: Option<String>,
    /// Bumped when the page closes or the filter changes, so a late answer is dropped.
    generation: u64,
    /// The type the page was opened on (`Route::NeedsAttention { type_key }`).
    opened: Option<String>,
    /// Set when this is the Overview's Needs attention card rather than the page.
    preview: Option<Preview>,
    /// The scroll position a restored view (history, §17.4) brings back once the cards are
    /// there.
    pending_scroll: Option<gpui::Point<gpui::Pixels>>,
}

/// What Back and Forward bring back (`Page::save_view`): the filters, the focused card and the
/// scroll position.
struct AttentionView {
    selected_type: Option<String>,
    account: String,
    sort: Sort,
    card: Option<String>,
    scroll: gpui::Point<gpui::Pixels>,
}

/// The Overview card's selection before it has a tab: a level no type is in, so the model
/// reads only the summary.
const NO_TAB: &str = "level:none";

/// The Overview card's own state: the selected tab.
#[derive(Default)]
struct Preview {
    tab: Option<String>,
}

impl AttentionPage {
    /// The page, on every type (`None`) or on one type.
    pub fn new(
        state: Entity<AppState>,
        type_key: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::build(state, type_key, None, window, cx)
    }

    /// The Overview's Needs attention card (issue #9): the page's tabs-and-preview form.
    pub fn preview(state: Entity<AppState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self::build(state, None, Some(Preview::default()), window, cx)
    }

    fn build(
        state: Entity<AppState>,
        opened: Option<String>,
        preview: Option<Preview>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let account_select = cx.new(|cx| {
            SelectState::new(
                vec![AccountChoice {
                    id: String::new(),
                    name: "All accounts".into(),
                }],
                Some(IndexPath::new(0)),
                window,
                cx,
            )
        });
        let sort_select = cx.new(|cx| {
            SelectState::new(
                Sort::ALL
                    .iter()
                    .map(|s| SharedString::from(s.label()))
                    .collect::<Vec<_>>(),
                Some(IndexPath::new(0)),
                window,
                cx,
            )
        });
        cx.subscribe_in(
            &account_select,
            window,
            |this, _, ev: &SelectEvent<Vec<AccountChoice>>, window, cx| {
                let SelectEvent::Confirm(value) = ev;
                this.set_account(value.clone().unwrap_or_default(), window, cx);
            },
        )
        .detach();
        cx.subscribe_in(
            &sort_select,
            window,
            |this, _, ev: &SelectEvent<Vec<SharedString>>, window, cx| {
                let SelectEvent::Confirm(Some(label)) = ev else {
                    return;
                };
                if let Some(sort) = Sort::ALL.into_iter().find(|s| s.label() == label.as_ref()) {
                    this.set_sort(sort, window, cx);
                }
            },
        )
        .detach();
        cx.subscribe_in(
            &live::hub(cx),
            window,
            |this, _, ev: &LiveEvent, window, cx| this.on_live(ev, window, cx),
        )
        .detach();
        cx.observe_in(&state, window, |this, _, window, cx| {
            if this.backend.is_none() {
                this.connect(window, cx);
            }
        })
        .detach();
        let mut this = AttentionPage {
            editor: None,
            edit_return: Default::default(),
            state,
            focus: cx.focus_handle().tab_stop(true),
            panel_focus: cx.focus_handle().tab_stop(true),
            model: Model::new(),
            backend: None,
            selected: None,
            scroll: ScrollHandle::new(),
            live: HashMap::new(),
            account_select,
            sort_select,
            accounts_shown: Vec::new(),
            fields: HashMap::new(),
            offers: HashMap::new(),
            fields_for: None,
            generation: 0,
            opened: opened.clone(),
            preview,
            pending_scroll: None,
        };
        // Opened on one type: its chip is pressed and only its reads are made. The Overview's
        // card reads nothing but the summary until it has a tab.
        this.model.selected = if this.preview.is_some() {
            Some(NO_TAB.into())
        } else {
            opened
        };
        this.connect(window, cx);
        this
    }

    /// Find where reads go (the signed-in server, or synthetic data) and start.
    fn connect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let state = self.state.read(cx);
        let backend = if let Some(api) = state.api.clone() {
            Some(Backend::Server(api))
        } else if state.config.synthetic {
            Some(Backend::Synthetic(synthetic_fake(cx)))
        } else {
            None
        };
        let Some(backend) = backend else { return };
        self.backend = Some(backend);
        let effects = self.model.start();
        self.run(effects, window, cx);
    }

    /// The model, for the in-process tests.
    pub fn model(&self) -> &Model {
        &self.model
    }

    /// The cards as drawn, for the in-process tests.
    pub fn cards(&self) -> Vec<Card> {
        self.view_cards()
    }

    /// The cards the list shows: the page's, or the Overview card's tab and its Done lines.
    fn view_cards(&self) -> Vec<Card> {
        match &self.preview {
            None => self.model.cards(),
            Some(p) => p
                .tab
                .as_deref()
                .map(|t| self.model.preview_cards(t))
                .unwrap_or_default(),
        }
    }

    /// The Overview card's selected tab.
    pub fn preview_tab(&self) -> Option<String> {
        self.preview.as_ref().and_then(|p| p.tab.clone())
    }

    /// Select one of the Overview card's tabs (a click, or the suite).
    pub fn pick_tab(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = &mut self.preview else { return };
        p.tab = Some(key.to_string());
        report::event(cx, "attention_tab", serde_json::json!({"tab": key}));
        let e = self.model.preview_select(key);
        self.run(e, window, cx);
    }

    /// The focused card's key.
    pub fn selected_key(&self) -> Option<String> {
        self.selected.clone()
    }

    /// Whether the open panel itself has the focus (not a field in it, not the list).
    pub fn panel_focused(&self, window: &Window) -> bool {
        self.panel_focus.is_focused(window)
    }

    /// Whether the list itself has the focus.
    pub fn list_focused(&self, window: &Window) -> bool {
        self.focus.is_focused(window)
    }

    // ---- effects ------------------------------------------------------------------------------

    fn run(&mut self, effects: Vec<Effect>, window: &mut Window, cx: &mut Context<Self>) {
        let mut queue: std::collections::VecDeque<Effect> = effects.into();
        while let Some(e) = queue.pop_front() {
            match e {
                Effect::Get {
                    key,
                    path,
                    query,
                    body,
                } => {
                    if let Some(Backend::Synthetic(fake)) = self.backend.clone() {
                        // The stand-in answers at once, so the walkthroughs stay deterministic.
                        let (status, v) =
                            fake.lock().expect("fake").get(&path, &query, body.as_ref());
                        let r = if (200..300).contains(&status) {
                            Ok(v)
                        } else {
                            Err(crate::attention::wire::error_detail(&v))
                        };
                        self.read_landed(&key, &r, cx);
                        queue.extend(self.model.read_done(&key, r));
                    } else {
                        self.fetch(key, path, query, body, window, cx);
                    }
                }
                Effect::Call {
                    method,
                    path,
                    body,
                    then,
                } => {
                    if let Some(Backend::Synthetic(fake)) = self.backend.clone() {
                        let answer = fake
                            .lock()
                            .expect("fake")
                            .send(method, &path, body.as_ref());
                        self.call_landed(&then, &path, Ok(answer.0), cx);
                        queue.extend(self.model.call_done(then, Ok(answer)));
                        let n = fake.lock().expect("fake").counted();
                        self.state.update(cx, |s, cx| {
                            if s.session.attention != Some(n) {
                                s.session.attention = Some(n);
                                cx.notify();
                            }
                        });
                    } else {
                        self.write(method, path, body, then, window, cx);
                    }
                }
                Effect::FeedSettings(route) => shell::feed_settings(route, window, cx),
                Effect::Navigate(route) => shell::navigate(route, window, cx),
                Effect::OpenRow(route, row) => shell::open_transaction(route, &row, window, cx),
                Effect::FocusPanel => window.focus(&self.panel_focus, cx),
                Effect::FocusList => window.focus(&self.focus, cx),
            }
        }
        if let Some(editor) = &self.editor {
            let key = format!("s:{}", editor.suggestion.id);
            if editor.saving && !self.model.busy.contains(&key) {
                if !self.model.errors.contains_key(&key) {
                    self.editor = None;
                    self.edit_return.restore(&self.focus, window, cx);
                } else if let Some(editor) = &mut self.editor {
                    editor.saving = false;
                }
            }
        }
        self.after_change(window, cx);
    }

    fn fetch(
        &mut self,
        key: ReadKey,
        path: String,
        query: Vec<(String, String)>,
        body: Option<serde_json::Value>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(backend) = self.backend.clone() else {
            return;
        };
        let generation = self.generation;
        let rx = backend
            .clone()
            .run(async move { backend.read(path, query, body).await });
        cx.spawn_in(window, async move |this, cx| {
            let result = rx
                .recv()
                .await
                .unwrap_or_else(|e| Err(crate::net::NetError::Other(e.to_string())));
            this.update_in(cx, |this, window, cx| {
                if this.generation != generation {
                    return;
                }
                let r = match result {
                    Ok(v) => Ok(v),
                    Err(e) => {
                        // A revoked grant or a changed identity is the app's to handle.
                        this.state.update(cx, |s, cx| s.request_failed(&e, cx));
                        // The card says it as a sentence (§17.4), never the server's raw text.
                        let (sentence, raw) = crate::kit::notice::error_sentence(&e);
                        log::warn!("attention read failed: {raw}");
                        Err(sentence)
                    }
                };
                this.read_landed(&key, &r, cx);
                let more = this.model.read_done(&key, r);
                this.run(more, window, cx);
            })
            .ok();
        })
        .detach();
    }

    fn write(
        &mut self,
        method: &'static str,
        path: String,
        body: Option<serde_json::Value>,
        then: Then,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(backend) = self.backend.clone() else {
            return;
        };
        let p = path.clone();
        let rx = backend
            .clone()
            .run(async move { backend.write(method, p, body).await });
        cx.spawn_in(window, async move |this, cx| {
            let result = rx
                .recv()
                .await
                .unwrap_or_else(|e| Err(crate::net::NetError::Other(e.to_string())));
            this.update_in(cx, |this, window, cx| {
                let answer = match result {
                    Ok(a) => Ok(a),
                    Err(e) => {
                        this.state.update(cx, |s, cx| s.request_failed(&e, cx));
                        let (sentence, raw) = crate::kit::notice::error_sentence(&e);
                        log::warn!("attention write failed: {raw}");
                        Err(sentence)
                    }
                };
                this.call_landed(
                    &then,
                    &path,
                    answer.as_ref().map(|a| a.0).map_err(Clone::clone),
                    cx,
                );
                let more = this.model.call_done(then, answer);
                this.run(more, window, cx);
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// The event report's evidence of a read (the desktop suite reads it).
    fn read_landed(
        &mut self,
        key: &ReadKey,
        r: &Result<serde_json::Value, String>,
        cx: &mut Context<Self>,
    ) {
        if *key != ReadKey::Summary {
            return;
        }
        match r {
            Ok(v) => {
                let types: Vec<serde_json::Value> = v
                    .get("types")
                    .and_then(|t| t.as_array())
                    .into_iter()
                    .flatten()
                    .filter(|t| t.get("count").and_then(|c| c.as_u64()).unwrap_or(0) > 0)
                    .map(|t| {
                        serde_json::json!({"key": t.get("key"), "title": t.get("title"),
                                           "count": t.get("count"), "level": t.get("level")})
                    })
                    .collect();
                let counted = v.get("counted").and_then(|c| c.as_u64());
                report::event(
                    cx,
                    "attention_summary",
                    serde_json::json!({"counted": counted, "types": types, "account": self.model.account}),
                );
                // The sidebar's count follows the unfiltered summary at once.
                if self.model.account.is_empty()
                    && let Some(n) = counted.and_then(|n| u32::try_from(n).ok())
                {
                    self.state.update(cx, |s, cx| {
                        if s.session.attention != Some(n) {
                            s.session.attention = Some(n);
                            cx.notify();
                        }
                    });
                }
            }
            Err(e) => report::event(cx, "attention_failed", serde_json::json!({"error": e})),
        }
    }

    fn call_landed(
        &mut self,
        then: &Then,
        path: &str,
        status: Result<u16, String>,
        cx: &mut Context<Self>,
    ) {
        let what = format!("{then:?}");
        let what = what
            .split([' ', '{', '('])
            .next()
            .unwrap_or_default()
            .to_string();
        report::event(
            cx,
            "attention_action",
            serde_json::json!({"call": what, "path": path, "status": status.as_ref().ok(),
                               "error": status.as_ref().err()}),
        );
    }

    /// Keep the selection, subscriptions, filter choices and panel fields in step.
    fn after_change(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.pin_tab(window, cx) {
            return;
        }
        let cards = self.view_cards();
        let keep = self
            .selected
            .as_ref()
            .is_some_and(|k| cards.iter().any(|c| &c.key == k));
        if !keep {
            self.selected = cards.first().map(|c| c.key.clone());
        }
        if keep && let Some(offset) = self.pending_scroll.take() {
            self.scroll.set_offset(offset);
        }
        self.sync_live(cx);
        self.sync_accounts(window, cx);
        self.sync_fields(window, cx);
        self.sync_offers(window, cx);
        cx.notify();
    }

    /// The Overview card's tab: the first (most urgent) once the counts arrive, then the
    /// person's; a tab that is gone (its type no longer listed) gives way to the first again.
    /// True when it picked one (the reads it needs are already running).
    fn pin_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(p) = &self.preview else {
            return false;
        };
        if self.model.summary.ready().is_none() {
            return false;
        }
        let tabs = self.model.preview_tabs(p.tab.as_deref());
        let current = p.tab.as_ref().filter(|k| tabs.iter().any(|t| &t.key == *k));
        // A selection the model dropped (its type no longer listed) is picked again.
        let model_lost = self.model.selected.is_none();
        if current.is_some() && !model_lost {
            return false;
        }
        let Some(first) = tabs.first().map(|t| t.key.clone()) else {
            // No tab: nothing to read but the summary.
            if let Some(p) = &mut self.preview {
                p.tab = None;
            }
            self.model.selected = Some(NO_TAB.into());
            return false;
        };
        if let Some(p) = &mut self.preview {
            p.tab = Some(first.clone());
        }
        let e = self.model.preview_select(&first);
        self.run(e, window, cx);
        true
    }

    fn sync_live(&mut self, cx: &mut Context<Self>) {
        if !matches!(self.backend, Some(Backend::Server(_))) {
            return;
        }
        let wanted: Vec<(ReadKey, Request)> = self
            .model
            .wanted()
            .into_iter()
            .filter(ReadKey::live)
            .map(|k| {
                let r = self.model.request(&k);
                (k, r)
            })
            .collect();
        self.live
            .retain(|k, (r, _)| wanted.iter().any(|(wk, wr)| wk == k && wr == r));
        for (k, (p, q)) in wanted {
            if self.live.contains_key(&k) {
                continue;
            }
            let pairs: Vec<(&str, &str)> =
                q.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
            let sub = live::subscribe(cx, "attention", &p, live::protocol::query(&pairs));
            self.live.insert(k, ((p, q), sub));
        }
    }

    fn on_live(&mut self, ev: &LiveEvent, window: &mut Window, cx: &mut Context<Self>) {
        let LiveEvent::Answer {
            id, status, body, ..
        } = ev
        else {
            return;
        };
        let Some(key) = self
            .live
            .iter()
            .find(|(_, (_, s))| s.id() == id)
            .map(|(k, _)| k.clone())
        else {
            return;
        };
        let r = if *status == 200 {
            Ok((**body).clone())
        } else {
            Err(crate::attention::wire::error_detail(body))
        };
        self.read_landed(&key, &r, cx);
        let more = self.model.read_done(&key, r);
        self.run(more, window, cx);
    }

    fn sync_accounts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(accounts) = self.model.accounts.ready() else {
            return;
        };
        let ids: Vec<String> = accounts.iter().map(|a| a.id.clone()).collect();
        if ids == self.accounts_shown {
            return;
        }
        self.accounts_shown = ids;
        let mut items = vec![AccountChoice {
            id: String::new(),
            name: "All accounts".into(),
        }];
        items.extend(accounts.iter().map(|a| AccountChoice {
            id: a.id.clone(),
            name: a.name.clone().into(),
        }));
        let current = items
            .iter()
            .position(|c| c.id == self.model.account)
            .unwrap_or(0);
        self.account_select.update(cx, |s, cx| {
            s.set_items(items, window, cx);
            s.set_selected_index(Some(IndexPath::new(current)), window, cx);
        });
    }

    /// The fields of the bank texts the cards offer: made with the offer, gone with it.
    fn sync_offers(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let views: Vec<OfferView> = self
            .model
            .cards()
            .into_iter()
            .flat_map(|c| c.offers)
            .collect();
        self.offers.retain(|k, f| {
            views
                .iter()
                .any(|v| v.key == *k && v.offer == f.read(cx).offer)
        });
        // A decided card changes its place in the list: the one that now has an offer is brought
        // back into view.
        let new = views.iter().find(|v| !self.offers.contains_key(&v.key));
        if let Some(host) = new.map(|v| v.key.host.clone())
            && let Some(ix) = self
                .view_cards()
                .iter()
                .position(|c| c.offers.iter().any(|o| o.key.host == host))
        {
            self.scroll.scroll_to_item(ix);
        }
        for v in views {
            let k = v.key.clone();
            let field = self.offers.entry(k.clone()).or_insert_with(|| {
                let mut id = format!("offer {} {}", k.host, k.schedule);
                if !k.expected.is_empty() {
                    id = format!("{id} {}", k.expected);
                }
                let offer = v.offer.clone();
                let field = cx.new(|cx| OfferField::new(id, offer, v.named, false, window, cx));
                cx.subscribe_in(&field, window, move |this, _, ev, window, cx| {
                    let e = match ev {
                        // The keyboard stays in the field.
                        OfferEvent::Edited => return this.model.offer_edited(&k),
                        OfferEvent::Add(text) => {
                            report::event(
                                cx,
                                "bank_text_added",
                                serde_json::json!({"schedule": k.schedule}),
                            );
                            this.model.also_match(&k, text)
                        }
                        OfferEvent::Close => {
                            this.model.drop_offer(&k);
                            Vec::new()
                        }
                    };
                    window.focus(&this.focus, cx);
                    this.run(e, window, cx);
                })
                .detach();
                field
            });
            field.update(cx, |f, cx| f.set_state(v.busy, v.error, cx));
        }
    }

    /// The open panel's text fields: made when it opens, filled from the model.
    fn sync_fields(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let view = self.model.open_panel_view();
        let key = self.model.panel.as_ref().map(|p| {
            format!(
                "{}|{}",
                p.card_key(),
                view.as_ref().map(|v| v.title.clone()).unwrap_or_default()
            )
        });
        let wanted: Vec<(&'static str, String)> = view
            .map(|v| v.fields.into_iter().map(|f| (f.key, f.value)).collect())
            .unwrap_or_default();
        if key != self.fields_for {
            self.fields.clear();
            self.fields_for = key;
        }
        self.fields
            .retain(|k, _| wanted.iter().any(|(w, _)| w == k));
        for (k, value) in wanted {
            if self.fields.contains_key(k) {
                continue;
            }
            let input = cx.new(|cx| InputState::new(window, cx).default_value(value));
            cx.subscribe_in(
                &input,
                window,
                move |this, input, ev: &InputEvent, window, cx| match ev {
                    InputEvent::Change => {
                        let text = input.read(cx).value().to_string();
                        this.model.panel_field(k, text);
                    }
                    InputEvent::PressEnter { .. } => {
                        let first = this
                            .model
                            .open_panel_view()
                            .and_then(|p| p.actions.into_iter().find(|a| a.enabled));
                        if let Some(a) = first {
                            let e = this.model.panel_act(&a.id);
                            this.run(e, window, cx);
                        }
                    }
                    _ => {}
                },
            )
            .detach();
            self.fields.insert(k, input);
        }
    }

    // ---- what the person does -------------------------------------------------------------

    fn set_account(&mut self, account: String, window: &mut Window, cx: &mut Context<Self>) {
        self.generation += 1;
        let e = self.model.set_account(account);
        report::event(
            cx,
            "attention_filter",
            serde_json::json!({"account": self.model.account}),
        );
        self.run(e, window, cx);
    }

    fn set_sort(&mut self, sort: Sort, window: &mut Window, cx: &mut Context<Self>) {
        let e = self.model.set_sort(sort);
        report::event(
            cx,
            "attention_sort",
            serde_json::json!({"sort": sort.param()}),
        );
        self.run(e, window, cx);
    }

    /// Choose the Account filter by account id ("" for all), as the select does.
    pub fn choose_account(&mut self, account: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.set_account(account.to_string(), window, cx);
    }

    pub fn choose_sort(&mut self, sort: Sort, window: &mut Window, cx: &mut Context<Self>) {
        self.set_sort(sort, window, cx);
    }

    fn select_type(&mut self, key: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        report::event(cx, "attention_type", serde_json::json!({"type": key}));
        let e = self.model.select_type(key);
        self.run(e, window, cx);
    }

    fn index(&self, cards: &[Card]) -> usize {
        self.selected
            .as_ref()
            .and_then(|k| cards.iter().position(|c| &c.key == k))
            .unwrap_or(0)
    }

    fn select(&mut self, ix: usize, cx: &mut Context<Self>) {
        let cards = self.view_cards();
        if cards.is_empty() {
            return;
        }
        let ix = ix.min(cards.len() - 1);
        self.selected = Some(cards[ix].key.clone());
        self.scroll.scroll_to_item(ix);
        cx.notify();
    }

    fn step(&mut self, delta: isize, cx: &mut Context<Self>) {
        let cards = self.view_cards();
        let ix = self.index(&cards) as isize + delta;
        self.select(ix.max(0) as usize, cx);
    }

    /// Press the focused card's `n`th button (1-based).
    fn press(&mut self, n: usize, window: &mut Window, cx: &mut Context<Self>) {
        let cards = self.view_cards();
        let Some(card) = cards.get(self.index(&cards)) else {
            return;
        };
        let Some(a) = card.actions.get(n.saturating_sub(1)).filter(|a| a.enabled) else {
            return;
        };
        self.act(card.key.clone(), a.clone(), window, cx);
    }

    fn act(&mut self, key: String, a: Act, window: &mut Window, cx: &mut Context<Self>) {
        report::event(
            cx,
            "attention_press",
            serde_json::json!({"card": key, "action": a.label}),
        );
        self.selected = Some(key.clone());
        // A press can come from a screen reader on a card below the fold (#28): bring the card,
        // and the panel the press may open, into view.
        if let Some(ix) = self.view_cards().iter().position(|c| c.key == key) {
            self.scroll.scroll_to_item(ix);
        }
        if matches!(a.id, ActId::EditSuggestion) {
            self.start_edit(&key, window, cx);
            return;
        }
        let e = if matches!(a.id, ActId::Retry)
            && key.starts_with("x:")
            && self.model.summary.ready().is_none()
        {
            self.model.retry_summary()
        } else {
            self.model.act(&key, &a.id)
        };
        self.run(e, window, cx);
    }

    fn press_panel(&mut self, n: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(a) = self
            .model
            .open_panel_view()
            .and_then(|p| p.actions.get(n.saturating_sub(1)).cloned())
            .filter(|a| a.enabled)
        else {
            return;
        };
        self.panel_button(a, window, cx);
    }

    fn panel_button(&mut self, a: Act, window: &mut Window, cx: &mut Context<Self>) {
        report::event(
            cx,
            "attention_press",
            serde_json::json!({"panel": true, "action": a.label}),
        );
        let e = self.model.panel_act(&a.id);
        self.run(e, window, cx);
    }

    fn open_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let cards = self.view_cards();
        let Some(card) = cards.get(self.index(&cards)).cloned() else {
            return;
        };
        if let Some(kind) = agent_panel::take_pick(cx) {
            ask_agent(kind, Some(agent_anchor(&card)), window, cx);
            return;
        }
        report::event(
            cx,
            "item_opened",
            serde_json::json!({"page": "needs-attention", "item": card.key, "route": card.open.as_ref().map(Route::kind)}),
        );
        if let Some(e) = card.open_effect() {
            self.run(vec![e], window, cx);
        }
    }
}

/// The synthetic attention stand-in, one per app (it outlives a page, as a server would).
fn synthetic_fake(cx: &mut App) -> Arc<Mutex<synthetic::Fake>> {
    struct FakeGlobal(Arc<Mutex<synthetic::Fake>>);
    impl gpui::Global for FakeGlobal {}
    if let Some(g) = cx.try_global::<FakeGlobal>() {
        return g.0.clone();
    }
    let fake = Arc::new(Mutex::new(synthetic::Fake::new()));
    cx.set_global(FakeGlobal(fake.clone()));
    fake
}

/// What the agent hears a card as (L5): a late bill is its transaction, a review row its
/// account, any other card the page with the card's words.
pub fn agent_anchor(card: &Card) -> Anchor {
    let label = format!("Needs attention: {}", card.label());
    let api = match &card.anchor {
        AnchorOf::Transaction { id, account_id } => ApiAnchor::Transaction {
            transaction_id: id.clone(),
            account_id: account_id.clone(),
            label: Some(label.clone()),
            filters: None,
        },
        AnchorOf::Account { id } => ApiAnchor::Account {
            account_id: id.clone(),
            field: None,
            label: Some(label.clone()),
        },
        AnchorOf::Item => {
            return Anchor::page_item(&Route::NeedsAttention { type_key: None }, label);
        }
    };
    Anchor { label, api }
}

/// Ask the agent about a card (or enter pick mode, with none).
pub fn ask_agent(kind: AskKind, anchor: Option<Anchor>, window: &mut Window, cx: &mut App) {
    agent_panel::ask(kind, anchor.into_iter().collect(), window, cx);
}

impl Focusable for AttentionPage {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Page for AttentionPage {
    fn route(&self) -> Route {
        Route::NeedsAttention {
            type_key: self.opened.clone(),
        }
    }

    fn hints(&self) -> &'static [CommandId] {
        &[
            CommandId::SelectNext,
            CommandId::ItemAction,
            CommandId::OpenItem,
        ]
    }

    fn draws_header(&self) -> bool {
        self.preview.is_none()
    }

    fn save_view(&self, _window: &Window, _cx: &App) -> Option<crate::pages::ViewState> {
        if self.preview.is_some() {
            return None;
        }
        Some(crate::pages::ViewState::new(AttentionView {
            selected_type: self.model.selected.clone(),
            account: self.model.account.clone(),
            sort: self.model.sort,
            card: self.selected.clone(),
            scroll: self.scroll.offset(),
        }))
    }

    fn restore_view(
        &mut self,
        view: crate::pages::ViewState,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(v) = view.take::<AttentionView>() else {
            return;
        };
        if v.sort != self.model.sort {
            if let Some(ix) = Sort::ALL.iter().position(|s| *s == v.sort) {
                self.sort_select.update(cx, |s, cx| {
                    s.set_selected_index(Some(IndexPath::new(ix)), window, cx)
                });
            }
            self.set_sort(v.sort, window, cx);
        }
        if v.account != self.model.account {
            self.accounts_shown.clear();
            self.set_account(v.account, window, cx);
        }
        if v.selected_type != self.model.selected {
            self.select_type(v.selected_type, window, cx);
        }
        self.selected = v.card;
        self.pending_scroll = Some(v.scroll);
        self.after_change(window, cx);
    }

    fn anchor(&self, window: &Window, cx: &App) -> Option<Anchor> {
        if !(self.focus.contains_focused(window, cx)
            || self.panel_focus.contains_focused(window, cx))
        {
            return None;
        }
        let cards = self.view_cards();
        cards.get(self.index(&cards)).map(agent_anchor)
    }
}

impl Drop for AttentionPage {
    fn drop(&mut self) {
        self.generation += 1;
    }
}

// ---- drawing ------------------------------------------------------------------------------------

fn tone_colour(tone: Tone, t: &crate::theme::Tokens) -> gpui::Hsla {
    match tone {
        Tone::Normal => hsla(t.text),
        Tone::Muted => hsla(t.text_secondary),
        Tone::Warning => hsla(t.warning),
        Tone::Success => hsla(t.positive),
        Tone::Danger => hsla(t.negative),
    }
}

/// A card's button in the kit's looks (§17.4 "Controls"): a link goes somewhere.
fn styled(b: Button, style: Style) -> Button {
    use crate::kit::controls::{Kind, styled as kit};
    match style {
        Style::Primary => kit(b, Kind::Main),
        Style::Outline => kit(b, Kind::Standard),
        Style::Ghost => kit(b, Kind::Quiet),
        Style::Danger => kit(b, Kind::Destructive),
        Style::Link => b.link().role(Role::Link),
    }
}

/// A card's or a panel's button: its label, an accessible name with its number key, and the
/// number shown beside it while its card has the focus.
fn action_button(id: String, a: &Act, n: usize, show_key: bool) -> Button {
    let name = a.name.clone().unwrap_or_else(|| a.label.clone());
    let named = if n <= 9 { format!("{name}, {n}") } else { name };
    let label = if show_key && n <= 9 {
        format!("{n}  {}", a.label)
    } else {
        a.label.clone()
    };
    let mut b = Button::new(gpui::ElementId::Name(id.clone().into()))
        .label(label)
        .accessibility_id(SharedString::from(id))
        .accessibility_label(named)
        .with_size(Size::Small)
        .disabled(!a.enabled);
    if let Some(h) = &a.hint {
        b = b.tooltip(h.clone());
    }
    styled(b, a.style)
}

fn table_el(
    table: &crate::attention::model::Table,
    t: &crate::theme::Tokens,
    window: &Window,
    cx: &mut App,
) -> gpui::Div {
    use crate::pages::columns::{Sample, Text, fit};
    let amount_width = fit(Sample::Estimate, Text::SMALL, 118.0, window, cx);
    let date_width = fit(Sample::Date, Text::SMALL, 72.0, window, cx);
    let row = |cells: &[String], header: bool| {
        div()
            .flex()
            .gap_2()
            .text_xs()
            .when(header, |d| d.text_color(hsla(t.text_secondary)))
            .children(table.headers.iter().enumerate().map(|(i, column)| {
                let cell = div()
                    .min_w_0()
                    .child(cells.get(i).cloned().unwrap_or_default());
                match column.as_str() {
                    "Amount" => cell
                        .w(amount_width)
                        .max_w(gpui::relative(0.34))
                        .flex_shrink_0()
                        .text_right(),
                    "Row" => cell.w(px(62.0)).max_w(gpui::relative(0.19)).flex_shrink_0(),
                    "Date" => cell
                        .w(date_width)
                        .max_w(gpui::relative(0.24))
                        .flex_shrink_0(),
                    _ => cell.flex_1(),
                }
            }))
    };
    div()
        .flex()
        .flex_col()
        .gap_1()
        .when(table.headers.iter().any(|h| !h.is_empty()), |d| {
            d.child(row(&table.headers, true))
        })
        .children(table.rows.iter().map(|r| row(r, false)))
}

impl AttentionPage {
    /// A press handler for `ui::on_press`: `f` runs on this page.
    fn pressed(
        cx: &Context<Self>,
        f: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> impl Fn(&mut Window, &mut App) + 'static {
        let this = cx.entity().downgrade();
        move |window, cx| {
            this.update(cx, |this, cx| f(this, window, cx)).ok();
        }
    }

    /// A type chip: a toggle chip with the type's count; a problem type carries the warning dot
    /// (the web's marker), so problems read as problems before their words do.
    fn chip_el(&self, chip: &Chip, ix: usize, cx: &mut Context<Self>) -> impl IntoElement {
        let t = tokens(cx);
        let label = match chip.count {
            Some(n) => format!("{}  {n}", chip.title),
            None => chip.title.clone(),
        };
        let name = format!(
            "{}{}{}",
            if chip.problem { "Problem: " } else { "" },
            chip.title,
            chip.count.map(|n| format!(", {n}")).unwrap_or_default()
        );
        let key = chip.key.clone();
        let b = crate::kit::controls::styled(
            Button::new(("attention-chip", ix))
                .with_size(Size::Small)
                .accessibility_label(name),
            crate::kit::controls::Kind::Standard,
        )
        .rounded(gpui_component::button::ButtonRounded::Large)
        .selected(chip.pressed)
        .toggled(chip.pressed)
        .when(chip.problem, |b| {
            b.child(div().size(px(7.0)).rounded_full().bg(hsla(t.warning)))
        })
        .child(
            div()
                .when(chip.quiet && !chip.pressed, |d| {
                    d.text_color(hsla(t.text_secondary))
                })
                .child(label),
        )
        .on_click(
            cx.listener(move |this, _, window, cx| this.select_type(key.clone(), window, cx)),
        );
        div()
            .debug_selector(move || format!("attention-chip-{ix}"))
            .flex_shrink_0()
            .child(b)
    }

    /// The type chips, one row per level: All with the problems and decisions, then
    /// Recommendations and Done for you each on its own row behind its title (the web's rows).
    fn chips_el(&self, chips: &[Chip], cx: &mut Context<Self>) -> impl IntoElement {
        let t = tokens(cx);
        let mut rows: Vec<(Option<String>, Vec<gpui::AnyElement>)> = Vec::new();
        for (i, c) in chips.iter().enumerate() {
            if c.level.is_some() || rows.is_empty() {
                rows.push((c.level.clone(), Vec::new()));
            }
            let el = self.chip_el(c, i, cx).into_any_element();
            if let Some(row) = rows.last_mut() {
                row.1.push(el);
            }
        }
        div()
            .id("attention-chips")
            .role(Role::Group)
            .aria_label("Filter by type")
            .flex()
            .flex_col()
            .gap_2()
            .children(rows.into_iter().map(|(level, row)| {
                div()
                    .flex()
                    .items_start()
                    .gap_2()
                    .when_some(level, |d, level| {
                        d.child(
                            div()
                                .w(gpui::rems(9.0))
                                .flex_shrink_0()
                                .pt_1()
                                .text_sm()
                                .text_color(hsla(t.text_secondary))
                                .child(level),
                        )
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_wrap()
                            .gap_2()
                            .children(row),
                    )
            }))
    }

    fn panel_el(
        &self,
        card_key: &str,
        p: &PanelView,
        cx: &mut Context<Self>,
        window: &Window,
    ) -> gpui::Stateful<gpui::Div> {
        let t = tokens(cx);
        let focused = self.panel_focus.contains_focused(window, cx);
        let n_choices = p.choices.len();
        div()
            .id("attention-panel")
            .role(Role::Region)
            .aria_label(p.title.clone())
            .track_focus(&self.panel_focus)
            .key_context(LIST)
            .on_action(cx.listener(|this, _: &SelectNext, _, cx| {
                this.model.panel_move(1);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &SelectPrev, _, cx| {
                this.model.panel_move(-1);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &OpenItem, window, cx| {
                let e = this.model.panel_choose(None);
                this.run(e, window, cx);
            }))
            .on_action(
                cx.listener(|this, a: &ItemAction, window, cx| this.press_panel(a.0, window, cx)),
            )
            .on_action(cx.listener(|this, _: &Dismiss, window, cx| {
                let e = this.model.close_panel();
                this.run(e, window, cx);
            }))
            .mt_2()
            .p_3()
            .flex()
            .flex_col()
            .gap_2()
            .rounded_md()
            .border_2()
            .border_color(if focused {
                hsla(t.accent)
            } else {
                hsla(t.border)
            })
            .bg(hsla(t.surface))
            .child(
                ui::heading("attention-panel-title", 3, p.title.clone())
                    .font_weight(gpui::FontWeight::SEMIBOLD),
            )
            .when_some(p.busy.clone(), |d, b| {
                d.child(
                    div()
                        .id("attention-panel-busy")
                        .role(Role::Status)
                        .aria_label(b.clone())
                        .text_color(hsla(t.text_secondary))
                        .child(b),
                )
            })
            .children(p.lines.iter().map(|l| {
                div()
                    .text_sm()
                    .text_color(tone_colour(l.tone, &t))
                    .child(l.text.clone())
            }))
            .when_some(p.table.as_ref(), |d, tb| {
                d.child(table_el(tb, &t, window, cx))
            })
            .when(n_choices > 0, |d| {
                d.child(
                    div()
                        .id("attention-panel-choices")
                        .role(Role::ListBox)
                        .aria_label(p.choices_label.clone())
                        .flex()
                        .flex_col()
                        .border_1()
                        .border_color(hsla(t.border))
                        .rounded_md()
                        .children(p.choices.iter().enumerate().map(|(i, c)| {
                            let chosen = p.chosen == Some(i);
                            let label = match &c.detail {
                                Some(dt) => format!("{} · {dt}", c.label),
                                None => c.label.clone(),
                            };
                            div()
                                .id(("attention-choice", i))
                                .role(Role::ListBoxOption)
                                .aria_label(label)
                                .aria_selected(chosen)
                                .aria_position_in_set(i + 1)
                                .aria_size_of_set(n_choices)
                                .when(chosen, |d| {
                                    d.aria_active_descendant().bg(hsla(t.selected_row))
                                })
                                .debug_selector(move || format!("attention-choice-{i}"))
                                .px_3()
                                .py_1()
                                .cursor_pointer()
                                .hover(move |s| s.bg(hsla(t.selected_row)))
                                .map(|d| {
                                    ui::on_press(
                                        d,
                                        Self::pressed(cx, move |this, window, cx| {
                                            window.focus(&this.panel_focus, cx);
                                            let e = this.model.panel_choose(Some(i));
                                            this.run(e, window, cx);
                                        }),
                                    )
                                })
                                .child(div().text_sm().child(c.label.clone()))
                                .when_some(c.detail.clone(), |d, dt| {
                                    d.child(
                                        div()
                                            .text_xs()
                                            .text_color(hsla(t.text_secondary))
                                            .child(dt),
                                    )
                                })
                        })),
                )
            })
            .children(p.checks.iter().enumerate().map(|(i, c)| {
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .debug_selector(move || format!("attention-check-{i}"))
                    .child(
                        Checkbox::new(("attention-check", i))
                            .label(c.label.clone())
                            .checked(c.checked)
                            .disabled(!c.enabled)
                            .when(p.chosen == Some(i) && n_choices == 0, |cb| {
                                cb.selected(true)
                            })
                            .map(|cb| {
                                let enabled = c.enabled;
                                ui::on_press(
                                    cb,
                                    Self::pressed(cx, move |this, window, cx| {
                                        if enabled {
                                            let e = this.model.panel_toggle(i);
                                            this.run(e, window, cx);
                                        }
                                    }),
                                )
                            }),
                    )
                    .children(c.detail.iter().map(|dl| {
                        div()
                            .ml_6()
                            .text_xs()
                            .text_color(hsla(t.text_secondary))
                            .child(dl.clone())
                    }))
            }))
            .children(p.fields.iter().filter_map(|f| {
                let input = self.fields.get(f.key)?;
                let key = f.key;
                Some(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .w(px(260.0))
                        .debug_selector(move || format!("attention-field-{key}"))
                        .child(
                            div()
                                .text_xs()
                                .text_color(hsla(t.text_secondary))
                                .child(f.label.clone()),
                        )
                        .child(Input::new(input).aria_label(f.label.clone())),
                )
            }))
            .when_some(p.error.clone(), |d, e| {
                d.child(
                    div()
                        .id("attention-panel-error")
                        .role(Role::Alert)
                        .aria_label(e.clone())
                        .text_sm()
                        .text_color(hsla(t.negative))
                        .child(e),
                )
            })
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .children(p.actions.iter().enumerate().map(|(i, a)| {
                        let id = format!("panel {card_key} {}", a.label);
                        let sel = id.clone();
                        let a2 = a.clone();
                        div()
                            .debug_selector(move || sel.clone())
                            .flex_shrink_0()
                            .child(ui::on_press(
                                action_button(id, a, i + 1, focused),
                                Self::pressed(cx, move |this, window, cx| {
                                    if a2.enabled {
                                        this.panel_button(a2.clone(), window, cx)
                                    }
                                }),
                            ))
                    })),
            )
    }

    /// One card; `(ix, n)` is its place in the list.
    fn card_el(
        &self,
        card: &Card,
        (ix, n): (usize, usize),
        focused: bool,
        selected: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let t = tokens(cx);
        let key = card.key.clone();
        if card.kind == CardKind::Link {
            return self
                .link_el(card, (ix, n), selected, focused, cx)
                .into_any_element();
        }
        let heading = card.kind == CardKind::Heading;
        let message = card.kind == CardKind::Message;
        let show_keys = focused || (selected && self.panel_focus.contains_focused(window, cx));
        let title_el = if heading {
            ui::heading(format!("attention-type-{ix}"), 2, card.title.clone())
                .text_base()
                .font_weight(if card.quiet {
                    gpui::FontWeight::MEDIUM
                } else {
                    gpui::FontWeight::SEMIBOLD
                })
                .text_color(if card.quiet {
                    hsla(t.text_secondary)
                } else {
                    hsla(t.text)
                })
        } else if card.kind == CardKind::Item
            && (card.type_key == "late_bills" || card.open_row.is_some())
            && card.open.is_some()
        {
            // A late bill's (or an unmatched entry's) name is a link that opens its row, as
            // Enter does (N6).
            let id = format!("attention-open-{ix}");
            let selector = id.clone();
            let link = ui::button(id.clone(), card.title.clone())
                .link()
                .accessibility_label(format!("Open {}", card.title));
            let link = ui::on_press(
                link,
                Self::pressed(cx, move |this, window, cx| {
                    window.focus(&this.focus, cx);
                    this.select(ix, cx);
                    this.open_selected(window, cx);
                }),
            );
            div()
                .id(gpui::ElementId::Name(format!("{id}-cell").into()))
                .debug_selector(move || selector.clone())
                .flex()
                .min_w_0()
                .child(link)
        } else {
            div()
                .id(gpui::ElementId::Name(
                    format!("attention-title-{ix}").into(),
                ))
                .when(message, |d| d.text_sm())
                .when(!message, |d| {
                    d.text_base().font_weight(gpui::FontWeight::SEMIBOLD)
                })
                .text_color(if message {
                    hsla(t.text_secondary)
                } else {
                    hsla(t.text)
                })
                // A long line (a type's help on the Overview's card) wraps inside the card.
                .min_w_0()
                .max_w_full()
                .child(card.title.clone())
        };
        let k2 = key.clone();
        // A heading keeps its Dismiss all or Confirm N beside its title, as the web does.
        let compact = card.compact || heading;
        let header = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .when(heading && card.problem, |d| {
                d.child(div().size(px(8.0)).rounded_full().bg(hsla(t.warning)))
            })
            .child(title_el)
            .when_some(card.count, |d, c| {
                d.child(
                    div()
                        .px_2()
                        .rounded_full()
                        .text_xs()
                        .border_1()
                        .border_color(if card.problem {
                            hsla(t.warning)
                        } else {
                            hsla(t.border)
                        })
                        .child(c.to_string()),
                )
            })
            .children(
                card.badges
                    .iter()
                    .filter(|(b, _)| !(heading && card.problem && b == "Problems"))
                    .map(|(b, tone)| {
                        div()
                            .px_1()
                            .rounded_sm()
                            .border_1()
                            .border_color(hsla(t.border))
                            .text_xs()
                            .text_color(tone_colour(*tone, &t))
                            .child(b.clone())
                    }),
            );
        let lines = card.lines.iter().map(|l| {
            div()
                .text_sm()
                .text_color(tone_colour(l.tone, &t))
                .child(l.text.clone())
        });
        let buttons = (!card.actions.is_empty()).then(|| {
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_2()
                .when(!compact, |d| d.justify_end())
                .children(card.actions.iter().enumerate().map(|(i, a)| {
                    let id = format!("act {} {}", card.key, a.label);
                    let sel = id.clone();
                    let (k, a2) = (card.key.clone(), a.clone());
                    div()
                        .debug_selector(move || sel.clone())
                        .flex_shrink_0()
                        .child(ui::on_press(
                            action_button(id, a, i + 1, show_keys),
                            Self::pressed(cx, move |this, window, cx| {
                                if a2.enabled {
                                    window.focus(&this.focus, cx);
                                    this.act(k.clone(), a2.clone(), window, cx)
                                }
                            }),
                        ))
                }))
        });
        let status = card.status.clone().map(|s| {
            div()
                .id(("attention-status", ix))
                .role(Role::Status)
                .aria_label(s.clone())
                .text_sm()
                .child(s)
        });
        let error = card.error.clone().map(|e| {
            div()
                .id(("attention-error", ix))
                .role(Role::Alert)
                .aria_label(e.clone())
                .text_sm()
                .text_color(hsla(t.negative))
                .child(e)
        });
        div()
            .id(("attention-card", ix))
            .role(Role::ListBoxOption)
            .aria_label(card.label())
            .aria_position_in_set(ix + 1)
            .aria_size_of_set(n)
            // Only while the list has the focus, as the Overview's lists.
            .aria_selected(focused)
            .when(selected, |d| d.aria_active_descendant())
            .debug_selector(move || format!("attention-card {k2}"))
            .flex()
            .flex_col()
            .gap_1()
            .px_3()
            .py_2()
            .when(heading, |d| d.mt_3())
            .rounded_md()
            .when(card.kind == CardKind::Item, |d| {
                d.my_1()
                    .border_1()
                    .border_color(hsla(if selected { t.accent } else { t.border }))
                    .bg(hsla(t.raised))
            })
            .when(heading && card.problem, |d| {
                d.border_l_2().border_color(hsla(t.warning))
            })
            .when(selected, |d| d.bg(hsla(t.selected_row)))
            .map(|d| {
                ui::on_press(
                    d,
                    Self::pressed(cx, move |this, window, cx| {
                        window.focus(&this.focus, cx);
                        this.select(ix, cx);
                        if agent_panel::picking(cx).is_some() {
                            this.open_selected(window, cx);
                        }
                    }),
                )
            })
            // A screen reader (or the suite) moving to the card focuses it, as a click does.
            .on_a11y_action(gpui::AccessibleAction::Focus, {
                let this = cx.entity().downgrade();
                move |_, window, cx| {
                    this.update(cx, |this, cx| {
                        window.focus(&this.focus, cx);
                        this.select(ix, cx);
                    })
                    .ok();
                }
            })
            .when_some(card.caption.clone(), |d, c| {
                d.child(
                    div()
                        .text_sm()
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(hsla(t.text_secondary))
                        .child(c),
                )
            })
            .map(|d| {
                if compact {
                    // One row: the name and its facts, then its buttons at the end; the buttons
                    // wrap under the facts where the window is narrow.
                    d.child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .justify_between()
                            .gap_x_4()
                            .gap_y_1()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(220.0))
                                    .flex()
                                    .flex_col()
                                    .child(header)
                                    .children(lines),
                            )
                            .children(buttons),
                    )
                } else {
                    d.child(header)
                        .children(lines)
                        .when_some(card.table.as_ref(), |d, tb| {
                            d.child(table_el(tb, &t, window, cx).mt_1())
                        })
                        .when_some(card.recorded.as_ref(), |d, r| {
                            let ground = if selected { t.selected_row } else { t.raised };
                            d.aria_description(r.recorded_words.clone()).children(
                                crate::pages::split_card::recorded_lines(r, "USD", ground, cx).map(
                                    |lines| {
                                        lines
                                            .debug_selector(|| "attention-recorded".into())
                                            .mt_2()
                                            // The tint of a changed line reaches past the
                                            // words, which start at the table's edge.
                                            .px_2()
                                            .ml(px(-8.0))
                                            .max_w(px(420.0))
                                            .text_sm()
                                    },
                                ),
                            )
                        })
                        .children(buttons.map(|b| b.mt_1()))
                }
            })
            .children(status)
            .children(error)
            .children(
                card.offers
                    .iter()
                    .filter_map(|v| Some(div().mt_1().child(self.offers.get(&v.key)?.clone()))),
            )
            .when_some(card.panel.as_ref(), |d, p| {
                d.child(self.panel_el(&card.key, p, cx, window))
            })
            .into_any_element()
    }

    /// A link on to the page ("See all 5 late bills"): one entry of the list, drawn as its
    /// button at the right.
    fn link_el(
        &self,
        card: &Card,
        (ix, n): (usize, usize),
        selected: bool,
        focused: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let t = tokens(cx);
        let k2 = card.key.clone();
        let a = card.actions.first().cloned();
        div()
            .id(("attention-card", ix))
            .role(Role::ListBoxOption)
            .aria_label(
                a.as_ref()
                    .and_then(|a| a.name.clone())
                    .unwrap_or_else(|| card.title.clone()),
            )
            .aria_position_in_set(ix + 1)
            .aria_size_of_set(n)
            // Only while the list has the focus, as the Overview's lists.
            .aria_selected(focused)
            .when(selected, |d| d.aria_active_descendant())
            .debug_selector(move || format!("attention-card {k2}"))
            .flex()
            .justify_end()
            .px_3()
            .py_1()
            .rounded_md()
            .when(selected, |d| d.bg(hsla(t.selected_row)))
            .on_a11y_action(gpui::AccessibleAction::Focus, {
                let this = cx.entity().downgrade();
                move |_, window, cx| {
                    this.update(cx, |this, cx| {
                        window.focus(&this.focus, cx);
                        this.select(ix, cx);
                    })
                    .ok();
                }
            })
            .when_some(a, |d, a| {
                let id = format!("act {} {}", card.key, a.label);
                let sel = id.clone();
                let (k, a2) = (card.key.clone(), a.clone());
                d.child(
                    div()
                        .debug_selector(move || sel.clone())
                        .child(ui::on_press(
                            action_button(id, &a, 1, focused),
                            Self::pressed(cx, move |this, window, cx| {
                                window.focus(&this.focus, cx);
                                this.act(k.clone(), a2.clone(), window, cx)
                            }),
                        )),
                )
            })
    }
}

impl AttentionPage {
    /// The cards as one focusable list: j/k, Enter, the number keys, a click focuses a card.
    fn list_el(
        &self,
        cards: &[Card],
        window: &Window,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let n = cards.len();
        let sel = self.index(cards);
        let list_focused = self.focus.contains_focused(window, cx);
        let mut items = Vec::with_capacity(n);
        for (ix, c) in cards.iter().enumerate() {
            items.push(
                self.card_el(c, (ix, n), ix == sel && list_focused, ix == sel, window, cx)
                    .into_any_element(),
            );
        }
        div()
            .id("attention-items")
            .role(Role::ListBox)
            .aria_label(format!("Needs attention, {n} items"))
            .track_focus(&self.focus)
            .key_context(LIST)
            .on_action(cx.listener(|this, _: &SelectNext, _, cx| this.step(1, cx)))
            .on_action(cx.listener(|this, _: &SelectPrev, _, cx| this.step(-1, cx)))
            .on_action(cx.listener(|this, _: &SelectFirst, _, cx| this.select(0, cx)))
            .on_action(cx.listener(|this, _: &SelectLast, _, cx| this.select(usize::MAX, cx)))
            .on_action(cx.listener(|this, _: &OpenItem, window, cx| this.open_selected(window, cx)))
            .on_action(cx.listener(|this, a: &ItemAction, window, cx| this.press(a.0, window, cx)))
            .flex()
            .flex_col()
            .gap_1()
            .p_1()
            .rounded_md()
            .border_2()
            .border_color(ui::focus_border(list_focused, cx))
            .children(items)
    }

    /// The Overview's Needs attention card: the counted numbers, the tabs, the selected tab's
    /// entries and the Done for you lines (web `components/NeedsAttention.tsx`).
    fn render_preview(&mut self, window: &mut Window, cx: &mut Context<Self>) -> gpui::AnyElement {
        let t = tokens(cx);
        let picked = self.preview_tab();
        let tabs = self.model.preview_tabs(picked.as_deref());
        let current = tabs.iter().find(|x| Some(&x.key) == picked.as_ref());
        let problems = self.model.problems_level_title();
        let badges = self.model.level_badges();
        let clear = self.model.preview_clear_line(current);
        let state = match &self.model.summary {
            crate::attention::model::Load::Failed(e) => {
                Some((true, format!("Needs attention could not be checked: {e}")))
            }
            crate::attention::model::Load::Ready(_) => None,
            _ if self.backend.is_none() => Some((
                false,
                "Needs attention appears here once you are signed in.".to_string(),
            )),
            _ => Some((false, "Checking attention items…".to_string())),
        };
        let cards = self.view_cards();
        let strip = tabs.len() > 1;
        let tab_el =
            |tab: &crate::attention::model::preview::Tab, ix: usize, cx: &mut Context<Self>| {
                let selected = Some(&tab.key) == picked.as_ref();
                let label = match tab.count {
                    Some(n) => format!("{}  {n}", tab.title),
                    None => tab.title.clone(),
                };
                let key = tab.key.clone();
                div()
                    .debug_selector(move || format!("attention-tab-{ix}"))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap_1()
                    .when(tab.problem, |d| {
                        d.child(div().size(px(8.0)).rounded_full().bg(hsla(t.warning)))
                    })
                    .child(
                        Button::new(("attention-tab", ix))
                            .label(label)
                            .accessibility_label(tab.label(&problems))
                            .with_size(Size::Small)
                            .ghost()
                            .selected(selected)
                            .toggled(selected)
                            .map(|b| {
                                ui::on_press(
                                    b,
                                    Self::pressed(cx, move |this, window, cx| {
                                        this.pick_tab(&key, window, cx)
                                    }),
                                )
                            }),
                    )
            };
        let mut tab_row = div()
            .id("attention-tabs")
            .role(if strip { Role::TabList } else { Role::Group })
            .aria_label("Needs attention by type")
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2();
        if strip {
            for (ix, tab) in tabs.iter().enumerate() {
                tab_row = tab_row.child(tab_el(tab, ix, cx));
            }
        } else if let Some(tab) = current {
            // One tab: no strip, its title as the panel's heading.
            tab_row = tab_row.child(
                ui::heading(
                    "attention-tab-title",
                    3,
                    match tab.count {
                        Some(n) => format!("{}  {n}", tab.title),
                        None => tab.title.clone(),
                    },
                )
                .aria_label(tab.label(&problems))
                .font_weight(gpui::FontWeight::SEMIBOLD),
            );
        }
        div()
            .id("overview-attention")
            .role(Role::Region)
            .aria_label("Needs attention")
            .key_context("NeedsAttention")
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .rounded_md()
            .border_1()
            .border_color(hsla(t.border))
            .bg(hsla(t.raised))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(
                        ui::heading("overview-attention-title", 2, "Needs attention")
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .flex_1(),
                    )
                    .children(badges.into_iter().map(|(words, problem)| {
                        div()
                            .px_2()
                            .rounded_full()
                            .text_xs()
                            .border_1()
                            .border_color(if problem {
                                hsla(t.warning)
                            } else {
                                hsla(t.border)
                            })
                            .child(words)
                    })),
            )
            .when_some(state, |d, (failed, words)| {
                d.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .id("attention-state")
                                .role(if failed { Role::Alert } else { Role::Status })
                                .aria_label(words.clone())
                                .text_sm()
                                .text_color(if failed {
                                    hsla(t.negative)
                                } else {
                                    hsla(t.text_secondary)
                                })
                                .child(words),
                        )
                        .when(failed, |d| {
                            d.child(ui::tagged(
                                "attention-retry",
                                ui::button("attention-retry", "Retry attention checks").on_click(
                                    cx.listener(|this, _, window, cx| {
                                        let e = this.model.retry_summary();
                                        this.run(e, window, cx);
                                    }),
                                ),
                            ))
                        }),
                )
            })
            .when_some(clear, |d, c| {
                d.child(
                    div()
                        .id("attention-clear")
                        .role(Role::Status)
                        .aria_label(c)
                        .text_sm()
                        .child(c),
                )
            })
            .when(current.is_some() || strip, |d| d.child(tab_row))
            .when(!cards.is_empty(), |d| {
                d.child(self.list_el(&cards, window, cx))
            })
            .into_any_element()
    }
}

impl Render for AttentionPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.preview.is_some() {
            return self.render_preview(window, cx);
        }
        let t = tokens(cx);
        let cards = self.view_cards();
        let chips = self.model.chips();
        let sorts = self.model.sorts();
        let summary_state = match &self.model.summary {
            crate::attention::model::Load::Failed(e) => {
                Some((true, format!("Needs attention could not be checked: {e}")))
            }
            crate::attention::model::Load::Ready(_) => None,
            _ if self.backend.is_none() => Some((
                false,
                "Needs attention appears here once you are signed in.".to_string(),
            )),
            _ => Some((false, "Checking attention items…".to_string())),
        };
        let clear = self.model.clear_line();

        let list = self
            .list_el(&cards, window, cx)
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.scroll);

        div()
            .id("page")
            .role(Role::Main)
            .aria_label("Needs attention")
            .key_context("NeedsAttention")
            .size_full()
            .flex()
            .flex_col()
            .gap_3()
            .p_4()
            .child(
                PageHeader::new("Needs attention")
                    .fact("Problems to check, decisions to make, and optional recommendations, by type.")
                    .menu(ui::on_press(
                        crate::kit::controls::link("attention-bills", "Bills & income"),
                        |window, cx| shell::navigate(Route::BillsAndIncome, window, cx),
                    )),
            )
            .when(!chips.is_empty(), |d| d.child(self.chips_el(&chips, cx)))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_3()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .w(px(240.0))
                            .debug_selector(|| "attention-account".into())
                            .child(div().text_xs().text_color(hsla(t.text_secondary)).child("Account"))
                            .child(Select::new(&self.account_select).accessibility_label("Account").with_size(Size::Small)),
                    )
                    .when(sorts, |d| {
                        d.child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .w(px(240.0))
                                .debug_selector(|| "attention-sort".into())
                                .child(div().text_xs().text_color(hsla(t.text_secondary)).child("Suggestion order"))
                                .child(Select::new(&self.sort_select).accessibility_label("Suggestion order").with_size(Size::Small)),
                        )
                    }),
            )
            .when_some(summary_state, |d, (failed, words)| {
                d.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .id("attention-state")
                                .role(if failed { Role::Alert } else { Role::Status })
                                .aria_label(words.clone())
                                .text_sm()
                                .text_color(if failed { hsla(t.negative) } else { hsla(t.text_secondary) })
                                .child(words),
                        )
                        .when(failed, |d| {
                            d.child(ui::tagged(
                                "attention-retry",
                                ui::button("attention-retry", "Retry attention checks").on_click(cx.listener(
                                    |this, _, window, cx| {
                                        let e = this.model.retry_summary();
                                        this.run(e, window, cx);
                                    },
                                )),
                            ))
                        }),
                )
            })
            .when_some(clear, |d, c| {
                d.child(div().id("attention-clear").role(Role::Status).aria_label(c).text_sm().child(c))
            })
            .child(list)
            .when(self.editor.is_some(), |d| d.relative().child(self.edit_sheet(cx)))
            .into_any_element()
    }
}
