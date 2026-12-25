//! The docked agent panel (DESIGN.md §6, L6) and the agent seam pages call.
//!
//! The shell owns the panel's **frame**: a resizable right column, open across pages, shown and
//! hidden with `Ctrl+.` or the agent bar's button, resized by dragging its edge or with the arrow
//! keys on the focused edge. Its **content** is the person's threads with their agent (server
//! #1266): the thread list, then one thread with the person's messages, the agent's activity,
//! the answer (the Markdown subset, reference chips, a suggested change), "Show what changed",
//! Resend for an expired or cleared request, and the follow-up box.
//!
//! [`ask`] is the one entry point for asking: the shell's `a`, `c` and `p` keys, the agent bar's
//! buttons and a page's opened item in pick mode call it. With anchors (the focused item, or the
//! selected rows, L5) it opens the Ask popover; with none it enters pick mode, which the next
//! item a person opens (Enter or click) resolves through [`take_pick`] (L18). Before any agent
//! was ever heard from, asking shows the connect steps instead.

use crate::agent::api::{ApiAnchor, Entry, EntryKind, Mode, Outcome, ResolvedRef, Status, Thread};
use crate::agent::store::{AgentStore, StoreEvent};
use crate::agent::{time, words};
use crate::appearance::{hsla, tokens};
use crate::commands::{self, NarrowPanel, PANEL_SEPARATOR, ToggleAgentPanel, WidenPanel};
use crate::data::Row;
use crate::nav::Route;
use crate::report;
use crate::shell::agent_view;
use crate::ui;
use crate::ui::PressExt as _;
use gpui::{
    App, AppContext as _, Context, CursorStyle, Entity, FocusHandle, Focusable, Global,
    IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Render, Role,
    SharedString, WeakEntity, Window, div, prelude::*, px,
};
use gpui_component::input::{InputEvent, Textarea, TextareaState};
use serde_json::{Map, Value};

/// What a question is about: the focused row, figure, chart, item or the page (L5), as the
/// server's anchor plus the words its chip says.
#[derive(Clone, Debug, PartialEq)]
pub struct Anchor {
    /// What the chip says and a screen reader hears.
    pub label: String,
    pub api: ApiAnchor,
}

impl Anchor {
    pub fn kind(&self) -> &'static str {
        self.api.kind()
    }

    /// The page itself ("Ask about this page"): its route as the web app names it.
    pub fn page(route: &Route) -> Anchor {
        Self::page_item(route, route.title())
    }

    /// An item on a page that has no anchor kind of its own yet (a placeholder section): the
    /// page, with the item's words as the label.
    pub fn page_item(route: &Route, label: String) -> Anchor {
        let (path, filters) = web_route(route);
        Anchor {
            label: label.clone(),
            api: ApiAnchor::Page {
                route: path,
                title: route.title(),
                filters,
                label: Some(label),
            },
        }
    }

    pub fn account(id: &str, label: String) -> Anchor {
        Anchor {
            label: label.clone(),
            api: ApiAnchor::Account {
                account_id: id.into(),
                field: None,
                label: Some(label),
            },
        }
    }

    /// A register row.
    pub fn transaction(row: &Row, account_id: Option<&str>) -> Anchor {
        let id = row.id.clone();
        let label = row.anchor_label();
        Anchor {
            label: label.clone(),
            api: ApiAnchor::Transaction {
                transaction_id: id,
                account_id: account_id.map(String::from),
                label: Some(label),
                filters: None,
            },
        }
    }
}

/// The page's route as the web app names it, so the agent's prompt names the same page on
/// every client.
pub fn web_route(route: &Route) -> (String, Option<Map<String, Value>>) {
    match route {
        Route::Investments => ("/investments".into(), None),
        Route::Holding { account_id, symbol } => (
            format!(
                "/accounts/{account_id}/holdings/{}",
                url::form_urlencoded::byte_serialize(symbol.as_bytes())
                    .collect::<String>()
                    .replace('+', "%20")
            ),
            None,
        ),
        Route::Budgets => ("/budgets".into(), None),
        Route::Import => ("/import".into(), None),
        Route::Settings { section } if section.starts_with("audit/") => (
            "/settings/audit".into(),
            Some(Map::from_iter([(
                "request_id".into(),
                Value::String(section["audit/".len()..].into()),
            )])),
        ),
        Route::Settings { section } if section == "security/server" => {
            ("/settings/security".into(), None)
        }
        Route::Settings { section } if section == "setup" => ("/setup".into(), None),
        Route::Settings { section } => (
            if section.is_empty() {
                "/settings".into()
            } else {
                format!("/settings/{section}")
            },
            None,
        ),
        Route::Spending => ("/spending".into(), None),
        Route::AccountHoldings { account_id } => (format!("/accounts/{account_id}"), None),
        Route::Overview => ("/".into(), None),
        Route::NeedsAttention { type_key: None } => ("/needs-attention".into(), None),
        Route::NeedsAttention {
            type_key: Some(key),
        } => {
            let mut f = Map::new();
            f.insert("type".into(), Value::String(key.clone()));
            ("/needs-attention".into(), Some(f))
        }
        Route::BillsAndIncome => ("/schedules".into(), None),
        Route::EditSchedule { id } => {
            let mut f = Map::new();
            f.insert("edit".into(), Value::String(id.clone()));
            ("/schedules".into(), Some(f))
        }
        Route::Accounts => ("/accounts".into(), None),
        Route::Account { id, .. } | Route::AccountReview { id, .. } => {
            (format!("/accounts/{id}"), None)
        }
        Route::Selection { ids, note } => (
            "/selection".into(),
            Some(Map::from_iter([
                ("id".into(), serde_json::json!(ids)),
                ("note".into(), Value::String(note.clone())),
            ])),
        ),
        Route::Transactions { query } => {
            let mut filters = crate::search::Filters::parse(query).agent();
            crate::register::order::Order::parse(query).describe(&mut filters);
            ("/transactions".into(), Some(filters))
        }
        Route::Search { query } => {
            let mut f = Map::new();
            f.insert("q".into(), Value::String(query.clone()));
            ("/transactions".into(), Some(f))
        }
    }
}

/// A page the web names by its address (a page anchor's `route`), as this app's route: the
/// inverse of [`web_route`] for the pages the app has.
pub fn route_from_web(path: &str, filters: Option<&Map<String, Value>>) -> Option<Route> {
    let text = |k: &str| {
        filters
            .and_then(|f| f.get(k))
            .and_then(Value::as_str)
            .map(String::from)
    };
    let parts: Vec<&str> = path.trim_matches('/').split('/').collect();
    Some(match parts.as_slice() {
        [""] => Route::Overview,
        ["needs-attention"] => Route::NeedsAttention {
            type_key: text("type"),
        },
        ["schedules"] => match text("edit") {
            Some(id) => Route::EditSchedule { id },
            None => Route::BillsAndIncome,
        },
        ["transactions"] => {
            let mut query = url::form_urlencoded::Serializer::new(String::new());
            for (k, v) in filters.into_iter().flatten() {
                for value in v.as_array().cloned().unwrap_or_else(|| vec![v.clone()]) {
                    if let Some(value) = value.as_str() {
                        query.append_pair(k, value);
                    }
                }
            }
            Route::Transactions {
                query: query.finish(),
            }
        }
        ["spending"] => Route::Spending,
        ["investments"] => Route::Investments,
        ["budgets"] => Route::Budgets,
        ["import"] => Route::Import,
        ["setup"] => Route::Settings {
            section: "setup".into(),
        },
        ["settings"] => Route::Settings {
            section: String::new(),
        },
        ["settings", section] => Route::Settings {
            section: (*section).into(),
        },
        ["accounts"] => Route::Accounts,
        ["accounts", account, "holdings", symbol] => Route::Holding {
            account_id: (*account).into(),
            symbol: url::form_urlencoded::parse(format!("s={symbol}").as_bytes())
                .next()
                .map(|(_, v)| v.into_owned())
                .unwrap_or_default(),
        },
        ["selection"] => Route::Selection {
            ids: filters
                .and_then(|f| f.get("id"))
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(Value::as_str)
                        .map(String::from)
                        .collect()
                })
                .unwrap_or_default(),
            note: text("note").unwrap_or_default(),
        },
        _ => return None,
    })
}

/// Open what an anchor is about (R1: an "About" chip of the person's own message): its row,
/// account, schedule, holding or page, as the web's `targetPath` does.
pub fn open_anchor(a: &ApiAnchor, window: &mut Window, cx: &mut App) {
    let field = |fields: &Map<String, Value>, k: &str| {
        fields.get(k).and_then(Value::as_str).map(String::from)
    };
    // An investment item: its holding when it names one, else its account, else Investments.
    let investment = |fields: &Map<String, Value>, window: &mut Window, cx: &mut App| match (
        field(fields, "account_id"),
        field(fields, "symbol"),
    ) {
        (Some(account_id), Some(symbol)) => {
            crate::shell::navigate(Route::Holding { account_id, symbol }, window, cx)
        }
        (Some(account), None) => crate::shell::reveal("account", &account, window, cx),
        _ => crate::shell::navigate(Route::Investments, window, cx),
    };
    report::event(
        cx,
        "agent_anchor_opened",
        serde_json::json!({"kind": a.kind()}),
    );
    match a {
        ApiAnchor::Transaction { transaction_id, .. } => {
            crate::shell::reveal("transaction", transaction_id, window, cx)
        }
        ApiAnchor::Account { account_id, .. } => {
            crate::shell::reveal("account", account_id, window, cx)
        }
        ApiAnchor::BudgetLine { .. } => crate::shell::navigate(Route::Budgets, window, cx),
        ApiAnchor::ScheduleItem { schedule_id, .. } => {
            crate::shell::reveal("schedule", schedule_id, window, cx)
        }
        ApiAnchor::Chart {
            chart, account_id, ..
        } => match (chart.as_str(), account_id) {
            ("net_worth", _) => crate::shell::navigate(Route::Overview, window, cx),
            ("spending", _) => crate::shell::navigate(Route::Spending, window, cx),
            ("budget", _) => crate::shell::navigate(Route::Budgets, window, cx),
            (_, Some(account)) => crate::shell::reveal("account", account, window, cx),
            _ => crate::shell::navigate(Route::Investments, window, cx),
        },
        ApiAnchor::Figure { fields, .. }
        | ApiAnchor::PerformanceBreakdown { fields, .. }
        | ApiAnchor::Holding { fields, .. }
        | ApiAnchor::Lot { fields, .. }
        | ApiAnchor::Allocation { fields, .. }
        | ApiAnchor::TaxSummary { fields, .. }
        | ApiAnchor::Sale { fields, .. } => investment(fields, window, cx),
        ApiAnchor::SellEstimate { fields, .. } => match field(fields, "position_id") {
            Some(position) => crate::shell::reveal("holding", &position, window, cx),
            None => crate::shell::navigate(Route::Investments, window, cx),
        },
        ApiAnchor::Page { route, filters, .. } => {
            // An account's page: the shell knows its name.
            if let Some(id) = route
                .strip_prefix("/accounts/")
                .filter(|id| !id.is_empty() && !id.contains('/'))
            {
                crate::shell::reveal("account", id, window, cx);
                return;
            }
            match route_from_web(route, filters.as_ref()) {
                Some(r) => crate::shell::navigate(r, window, cx),
                None => crate::shell::notice("This saved page is unavailable.", window, cx),
            }
        }
    }
}

/// Open what an answer's reference names (R1): a lot opens its holding, as on the web; the
/// rest go where the shell takes them.
pub fn open_ref(kind: &str, id: &str, window: &mut Window, cx: &mut App) {
    if kind != "lot" {
        crate::shell::reveal(kind, id, window, cx);
        return;
    }
    let Some(store) = crate::agent::store::global(cx) else {
        return;
    };
    let handle = window.window_handle();
    store.update(cx, |s, cx| {
        s.lot_position(id, cx, move |position, cx| {
            handle
                .update(cx, |_, window, cx| match position {
                    Some(p) => crate::shell::reveal("holding", &p, window, cx),
                    None => crate::shell::navigate(Route::Investments, window, cx),
                })
                .ok();
        })
    });
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AskKind {
    /// Ask {agent} about the anchor (`a`).
    Ask,
    /// Have {agent} change the anchor (`c`).
    Change,
    /// Ask about this page (`p`).
    Page,
}

impl AskKind {
    pub fn mode(self) -> Mode {
        match self {
            AskKind::Change => Mode::Change,
            _ => Mode::Question,
        }
    }
}

/// The shell's handle on the panel, and whether pick mode is waiting for an item.
#[derive(Default)]
pub struct AgentGlobal {
    panel: Option<WeakEntity<AgentPanel>>,
    picking: Option<AskKind>,
    /// "+ add another item": the request being written, while pick mode finds one more item
    /// for it (its mode and items; its words stay in the Ask draft).
    adding: Option<(Mode, Vec<Anchor>)>,
}

/// "+ add another item" (the web's `addItem`): back to pick mode with the request's mode and
/// items kept; the next item picked joins them, and Esc goes back to the request as it was.
pub fn start_adding(mode: Mode, items: Vec<Anchor>, cx: &mut App) {
    let g = cx.default_global::<AgentGlobal>();
    g.adding = Some((mode, items));
    g.picking = Some(if mode == Mode::Change {
        AskKind::Change
    } else {
        AskKind::Ask
    });
    report::event(cx, "pick_mode", serde_json::json!({"kind": "add"}));
    cx.refresh_windows();
}

/// The request "+ add another item" set aside, taken (pick mode was cancelled: it opens again).
pub fn take_adding(cx: &mut App) -> Option<(Mode, Vec<Anchor>)> {
    cx.try_global::<AgentGlobal>()?;
    cx.global_mut::<AgentGlobal>().adding.take()
}

impl Global for AgentGlobal {}

/// Ask about `anchors` (up to 20), or enter pick mode when there are none. Before any agent was
/// heard from, the connect steps open instead.
pub fn ask(kind: AskKind, anchors: Vec<Anchor>, window: &mut Window, cx: &mut App) {
    let store = crate::agent::store::global(cx);
    if store.as_ref().is_some_and(|s| s.read(cx).never_connected()) {
        if cx.has_global::<AgentGlobal>() {
            cx.global_mut::<AgentGlobal>().picking = None;
        }
        report::event(
            cx,
            "agent_connect_steps",
            serde_json::json!({"from": format!("{kind:?}")}),
        );
        crate::shell::open_agent_popover(
            crate::shell::agent_cards::PopoverKind::Connect,
            window,
            cx,
        );
        return;
    }
    if anchors.is_empty() {
        cx.default_global::<AgentGlobal>().picking = Some(kind);
        report::event(
            cx,
            "pick_mode",
            serde_json::json!({"kind": format!("{kind:?}")}),
        );
        cx.refresh_windows();
        return;
    }
    cx.default_global::<AgentGlobal>().picking = None;
    // The item picked for "+ add another item" joins the request it was picked for.
    let (kind, anchors) = match cx.default_global::<AgentGlobal>().adding.take() {
        Some((mode, mut items)) => {
            for a in anchors {
                if items.len() < crate::agent::api::MAX_ANCHORS && !items.contains(&a) {
                    items.push(a);
                }
            }
            let kind = if mode == Mode::Change {
                AskKind::Change
            } else {
                AskKind::Ask
            };
            (kind, items)
        }
        None => (kind, anchors),
    };
    let first = &anchors[0];
    report::event(
        cx,
        "agent_ask",
        serde_json::json!({"kind": format!("{kind:?}"), "anchor_kind": first.kind(),
                           "anchor": first.label, "anchors": anchors.len(),
                           "target": first.api}),
    );
    crate::shell::compose(kind.mode(), anchors, window, cx);
}

/// The pick-mode question waiting for an item, if any; taking it ends pick mode. A page calls
/// this when an item is opened and asks instead of opening when it returns `Some`.
pub fn take_pick(cx: &mut App) -> Option<AskKind> {
    if !cx.has_global::<AgentGlobal>() {
        return None;
    }
    let kind = cx.global_mut::<AgentGlobal>().picking.take();
    if kind.is_some() {
        cx.refresh_windows();
    }
    kind
}

/// Whether pick mode is on (the agent bar shows its banner).
pub fn picking(cx: &App) -> Option<AskKind> {
    cx.try_global::<AgentGlobal>().and_then(|g| g.picking)
}

/// The agent's display name, for the rows a live change by the agent tags (issue #5).
pub fn agent_name(cx: &App) -> SharedString {
    crate::agent::store::global(cx)
        .map(|s| s.read(cx).agent_name().into())
        .unwrap_or_else(|| "Agent".into())
}

/// Cancel pick mode; true if it was on.
pub fn cancel_pick(cx: &mut App) -> bool {
    take_pick(cx).is_some()
}

/// Open the panel on a thread (a pin, a card's "Open in panel"), or on the thread list.
pub fn show_thread(id: Option<String>, focus_reply: bool, window: &mut Window, cx: &mut App) {
    let panel = cx
        .try_global::<AgentGlobal>()
        .and_then(|g| g.panel.clone())
        .and_then(|p| p.upgrade());
    if let Some(panel) = panel {
        panel.update(cx, |p, cx| p.show(id, focus_reply, window, cx));
    }
}

pub const MIN_WIDTH: Pixels = px(280.0);
pub const DEFAULT_WIDTH: Pixels = px(360.0);
const STEP: Pixels = px(24.0);

/// The resize edge beside the panel.
pub const EDGE: Pixels = px(5.0);

/// The panel's width `w` within a viewport `viewport` wide: never under [`MIN_WIDTH`], never
/// over half the window.
fn clamp_width(w: Pixels, viewport: Pixels) -> Pixels {
    let max = (viewport * 0.5).max(MIN_WIDTH);
    w.max(MIN_WIDTH).min(max)
}

/// Whether the open panel overlays the page instead of docking beside it (L55, Linux only).
/// `room` is the page's width without the panel; docked, the panel and its edge take `panel`
/// plus [`EDGE`] of it, and the page's register gets that less `inset`. Below `row`, the
/// register's narrowest complete row, the panel slides over the page and the page keeps its
/// full width under it.
pub fn overlays(room: Pixels, panel: Pixels, inset: Pixels, row: Pixels) -> bool {
    room - EDGE - panel - inset < row
}

/// The panel: its frame (open, width) and its thread views.
pub struct AgentPanel {
    pub open: bool,
    /// Opened or closed by the person or an answer; until then `open` follows the room (L55).
    chosen: bool,
    pub width: Pixels,
    store: Entity<AgentStore>,
    focus: FocusHandle,
    separator_focus: FocusHandle,
    answer_focus: FocusHandle,
    follow_up: Entity<TextareaState>,
    follow_mode: Option<Mode>,
    sending: bool,
    error: Option<String>,
    show_changes: bool,
    drag_from: Option<(Pixels, Pixels)>,
    /// The window width at the last render, so the panel never takes more than half of it.
    window_width: Pixels,
}

impl AgentPanel {
    pub fn new(store: Entity<AgentStore>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let follow_up = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(2, 6)
                .placeholder("Ask a follow-up…")
        });
        cx.subscribe_in(
            &follow_up,
            window,
            |this, _, ev: &InputEvent, window, cx| {
                if let InputEvent::PressEnter {
                    secondary: true, ..
                } = ev
                {
                    this.send_follow_up(window, cx);
                }
            },
        )
        .detach();
        cx.observe(&store, |_, _, cx| cx.notify()).detach();
        cx.subscribe_in(&store, window, |this, _, ev: &StoreEvent, window, cx| {
            if *ev == StoreEvent::ShowPanel && !this.open {
                this.chosen = true;
                this.open = true;
                report::event(cx, "agent_panel", serde_json::json!({"open": true}));
                let _ = window;
                cx.notify();
            }
        })
        .detach();
        let this = AgentPanel {
            open: true,
            chosen: false,
            width: DEFAULT_WIDTH,
            store,
            focus: cx.focus_handle().tab_stop(true),
            separator_focus: cx.focus_handle().tab_stop(true),
            answer_focus: cx.focus_handle().tab_stop(true),
            follow_up,
            follow_mode: None,
            sending: false,
            error: None,
            show_changes: false,
            drag_from: None,
            window_width: px(1280.0),
        };
        let weak = cx.entity().downgrade();
        cx.default_global::<AgentGlobal>().panel = Some(weak);
        this
    }

    pub fn agent_name(&self, cx: &App) -> String {
        self.store.read(cx).agent_name()
    }

    pub fn store(&self) -> &Entity<AgentStore> {
        &self.store
    }

    pub fn toggle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.chosen = true;
        self.open = !self.open;
        report::event(cx, "agent_panel", serde_json::json!({"open": self.open}));
        if self.open {
            window.focus(&self.focus, cx);
        }
        cx.notify();
    }

    /// Whether the person (or an answer) has opened or closed the panel since the app started;
    /// until then it follows the room (L55).
    pub fn chosen(&self) -> bool {
        self.chosen
    }

    /// Before any choice: open where the panel docks, closed where it would lie over the page.
    /// The focus stays where it is.
    pub fn follow_room(&mut self, docks: bool, cx: &mut Context<Self>) {
        if !self.chosen && self.open != docks {
            self.open = docks;
            report::event(cx, "agent_panel", serde_json::json!({"open": docks}));
            cx.notify();
        }
    }

    /// Open the panel on a thread, or the list; focus the follow-up box when asked to.
    pub fn show(
        &mut self,
        id: Option<String>,
        focus_reply: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.chosen = true;
        if !self.open {
            self.open = true;
            report::event(cx, "agent_panel", serde_json::json!({"open": true}));
        }
        if self.store.read(cx).open != id {
            self.show_changes = false;
            self.error = None;
            self.follow_mode = None;
        }
        self.store.update(cx, |s, cx| s.open_thread(id, cx));
        if focus_reply {
            self.follow_up.update(cx, |s, cx| s.focus(window, cx));
        } else {
            window.focus(&self.focus, cx);
        }
        cx.notify();
    }

    pub fn show_changes(&mut self, cx: &mut Context<Self>) {
        self.show_changes = true;
        cx.notify();
    }

    /// Where the answer's focus is (the desktop suite's screen-reader check focuses it).
    pub fn answer_focus(&self) -> &FocusHandle {
        &self.answer_focus
    }

    fn send_follow_up(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.sending {
            return;
        }
        let Some(thread) = self.store.read(cx).thread.clone() else {
            return;
        };
        let text = self.follow_up.read(cx).value().trim().to_string();
        if text.is_empty() {
            return;
        }
        let mode = self.follow_mode.unwrap_or(thread.follow_up_mode());
        self.sending = true;
        self.error = None;
        let this = cx.entity().downgrade();
        let input = self.follow_up.clone();
        let handle = window.window_handle();
        self.store.update(cx, |s, cx| {
            s.reply(&thread.id, text, mode, cx, move |r, cx| {
                this.update(cx, |p, cx| {
                    p.sending = false;
                    match r {
                        Ok(()) => {
                            p.follow_mode = None;
                            handle
                                .update(cx, |_, window, cx| {
                                    input.update(cx, |s, cx| s.set_value("", window, cx))
                                })
                                .ok();
                        }
                        Err(e) => p.error = Some(e),
                    }
                    cx.notify();
                })
                .ok();
            })
        });
        cx.notify();
    }

    fn resend(&mut self, id: String, cx: &mut Context<Self>) {
        self.sending = true;
        let this = cx.entity().downgrade();
        self.store.update(cx, |s, cx| {
            s.resend(&id, cx, move |r, cx| {
                this.update(cx, |p, cx| {
                    p.sending = false;
                    p.error = r.err();
                    cx.notify();
                })
                .ok();
            })
        });
        cx.notify();
    }

    fn clamp(&self, w: Pixels) -> Pixels {
        clamp_width(w, self.window_width)
    }

    /// The panel's width in a viewport `viewport` wide, as its next frame draws it.
    pub fn width_in(&self, viewport: Pixels) -> Pixels {
        clamp_width(self.width, viewport)
    }

    fn resize(&mut self, w: Pixels, cx: &mut Context<Self>) {
        let w = self.clamp(w);
        if w != self.width {
            self.width = w;
            report::event(
                cx,
                "agent_panel_width",
                serde_json::json!({"px": f32::from(w)}),
            );
            cx.notify();
        }
    }

    /// The resize edge: a focusable separator (arrow keys) that the pointer can drag.
    fn render_separator(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let t = tokens(cx);
        let focused = self.separator_focus.is_focused(window);
        div()
            .id("agent-panel-edge")
            .role(Role::Splitter)
            .aria_label("Agent panel width")
            .aria_keyshortcuts(commands::aria_keys(&["left", "right"]))
            .track_focus(&self.separator_focus)
            .tab_stop(true)
            .key_context(PANEL_SEPARATOR)
            .on_action(
                cx.listener(|this, _: &WidenPanel, _, cx| this.resize(this.width + STEP, cx)),
            )
            .on_action(
                cx.listener(|this, _: &NarrowPanel, _, cx| this.resize(this.width - STEP, cx)),
            )
            .w(EDGE)
            .h_full()
            .flex_shrink_0()
            .cursor(CursorStyle::ResizeLeftRight)
            .bg(if focused || self.drag_from.is_some() {
                hsla(t.accent)
            } else {
                hsla(t.border)
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, e: &MouseDownEvent, window, cx| {
                    this.drag_from = Some((e.position.x, this.width));
                    window.focus(&this.separator_focus, cx);
                    cx.notify();
                }),
            )
    }

    /// Mouse move and release for a drag in progress; the shell routes window-wide pointer
    /// events here so the drag keeps going when the pointer leaves the thin edge.
    pub fn on_drag_move(&mut self, e: &MouseMoveEvent, cx: &mut Context<Self>) {
        if let Some((x0, w0)) = self.drag_from {
            if e.pressed_button != Some(MouseButton::Left) {
                self.drag_from = None;
                cx.notify();
                return;
            }
            self.resize(w0 + (x0 - e.position.x), cx);
        }
    }

    pub fn on_drag_end(&mut self, _: &MouseUpEvent, cx: &mut Context<Self>) {
        if self.drag_from.take().is_some() {
            cx.notify();
        }
    }

    pub fn dragging(&self) -> bool {
        self.drag_from.is_some()
    }

    // ---- content ------------------------------------------------------------------------------------

    fn render_list(&mut self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let t = tokens(cx);
        let store = self.store.read(cx);
        let now = time::now();
        if !store.has_backend() {
            return agent_view::note(
                "agent-signed-out",
                "Sign in to see your agent’s threads.",
                cx,
            )
            .into_any_element();
        }
        let mut list = div()
            .id("agent-threads")
            .role(Role::List)
            .aria_label("Recent threads")
            .flex()
            .flex_col()
            .gap_1();
        for (ix, item) in store.threads.iter().enumerate() {
            let preview = item
                .text_preview
                .clone()
                .unwrap_or_else(|| "Message unavailable".into());
            let mut facts = format!(
                "{} · {} · {}",
                item.status.words(),
                item.mode.thread_label(),
                time::relative(&item.created_at, now).unwrap_or_default()
            );
            if item.new_answer() {
                facts.push_str(" · New answer");
            }
            let id = item.id.clone();
            list = list.child(
                div()
                    .id(("agent-thread-item", ix))
                    .role(Role::ListItem)
                    .flex()
                    .flex_col()
                    .py_1()
                    .border_b_1()
                    .border_color(hsla(t.border))
                    .child(ui::tagged(
                        thread_selector(ix),
                        // The question reads down the same left edge as its facts under it.
                        agent_view::wrapping_button(
                            SharedString::from(format!("agent-thread-{ix}")),
                            preview.clone(),
                        )
                        .accessibility_label(format!("{preview}, {facts}"))
                        // The panel's body scrolls: a screen reader's press must reach a
                        // thread out of view (#38).
                        .on_press(ui::pressed(cx, move |this, window, cx| {
                            this.show(Some(id.clone()), false, window, cx)
                        })),
                    ))
                    .child(
                        div()
                            .px_2()
                            .text_xs()
                            .text_color(hsla(if item.new_answer() {
                                t.agent
                            } else {
                                t.text_secondary
                            }))
                            .child(facts),
                    ),
            );
        }
        let empty = store.threads.is_empty();
        let more = store.more_threads;
        let error = store.threads_error.clone();
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                ui::heading("agent-threads-heading", 3, "Recent threads")
                    .font_weight(gpui::FontWeight::SEMIBOLD),
            )
            .when(empty, |d| {
                d.child(agent_view::note(
                    "agent-no-threads",
                    "No agent requests yet.",
                    cx,
                ))
            })
            .child(list)
            .when(more, |d| {
                d.child(ui::tagged(
                    "agent-older",
                    ui::button("agent-older", "Show older threads")
                        .on_press(ui::pressed(cx, |this, _, cx| {
                            this.store.update(cx, |s, cx| s.load_more_threads(cx))
                        })),
                ))
            })
            .when_some(error, |d, e| {
                d.child(agent_view::error_line("agent-threads-error", e, cx))
            })
            .into_any_element()
    }

    fn render_entry(
        &self,
        thread: &Thread,
        e: &Entry,
        latest_answer: bool,
        name: &str,
        now: i64,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let t = tokens(cx);
        let when = time::relative(&e.at, now).unwrap_or_default();
        match e.kind {
            EntryKind::Question | EntryKind::Reply => {
                let text = e
                    .text
                    .clone()
                    .unwrap_or_else(|| "Message unavailable".into());
                let facts = format!(
                    "{} · {} · {}",
                    e.author_name
                        .clone()
                        .unwrap_or_else(|| "Purser user".into()),
                    e.mode.unwrap_or(thread.mode).thread_label(),
                    when
                );
                div()
                    .id(SharedString::from(format!("entry-{}", e.id)))
                    .role(Role::Article)
                    .aria_label(format!("Your message: {text}"))
                    .ml_4()
                    .p_2()
                    .rounded_md()
                    .bg(hsla(t.surface))
                    .flex()
                    .flex_col()
                    .gap_1()
                    .when(e.kind == EntryKind::Question, |d| {
                        d.child(div().flex().flex_wrap().gap_1().children(
                            thread.anchors.iter().enumerate().map(|(i, a)| {
                                agent_view::about_chip(format!("agent-about-{}-{i}", e.id), a)
                            }),
                        ))
                    })
                    .child(div().child(text))
                    .child(
                        div()
                            .text_xs()
                            .text_color(hsla(t.text_secondary))
                            .child(facts),
                    )
                    .into_any_element()
            }
            EntryKind::Answer => {
                let changes = self.store.read(cx).changes.clone();
                let count = changes.as_ref().map(|c| c.count_for_answer(&e.id));
                let footer = words::answer_footer(name, &when, count);
                let text = e
                    .text
                    .clone()
                    .unwrap_or_else(|| "Answer unavailable".into());
                let mut d = div()
                    .id(SharedString::from(format!("answer-{}", e.id)))
                    .role(Role::Article)
                    .aria_label(format!("{name}’s answer"))
                    .flex()
                    .flex_col()
                    .gap_2();
                if e.outcome == Some(Outcome::CouldNot) {
                    d = d.child(
                        div()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(format!("{name} could not finish this.")),
                    );
                }
                let text_id = if latest_answer {
                    "agent-answer".to_string()
                } else {
                    format!("agent-answer-text-{}", e.id)
                };
                let mut body = agent_view::answer_text(text_id, &text, cx)
                    .p_2()
                    .rounded_md()
                    .border_1()
                    .border_color(hsla(t.border));
                if latest_answer {
                    let this = cx.entity().downgrade();
                    body = body
                        .track_focus(&self.answer_focus)
                        .tab_stop(true)
                        .on_a11y_action(gpui::AccessibleAction::Focus, move |_, window, cx| {
                            this.update(cx, |p, cx| window.focus(&p.answer_focus, cx))
                                .ok();
                        });
                }
                d = d.child(body);
                if !e.refs.is_empty() {
                    let store = self.store.read(cx);
                    let refs: Vec<(ResolvedRef, String)> = e
                        .refs
                        .iter()
                        .map(|r| (r.clone(), store.ref_words(r)))
                        .collect();
                    d = d.child(div().flex().flex_wrap().gap_1().children(
                        refs.iter().enumerate().map(|(i, (r, words))| {
                            agent_view::ref_chip(
                                format!("agent-ref-{}-{i}", e.id),
                                r,
                                words.clone(),
                                cx,
                            )
                        }),
                    ));
                }
                d = d.child(
                    div()
                        .text_xs()
                        .text_color(hsla(t.text_secondary))
                        .child(footer),
                );
                if let Some(s) = &e.suggested_change
                    && !thread.anchors.is_empty()
                {
                    let anchors = thread.anchors.clone();
                    let suggestion = s.clone();
                    // The whole suggestion, wrapped: never cut off (R2).
                    d = d.child(ui::tagged(
                        "agent-suggested",
                        agent_view::wrapping_button("agent-suggested", format!("Have {name} {s}"))
                            .on_press(move |window, cx| {
                                let anchors: Vec<Anchor> = anchors
                                    .iter()
                                    .map(|a| Anchor {
                                        label: a.display(),
                                        api: a.clone(),
                                    })
                                    .collect();
                                crate::shell::compose_with_text(
                                    Mode::Change,
                                    anchors,
                                    suggestion.clone(),
                                    window,
                                    cx,
                                );
                            }),
                    ));
                }
                d.into_any_element()
            }
            EntryKind::Activity | EntryKind::System => div()
                .pl_2()
                .border_l_2()
                .border_color(hsla(t.border))
                .text_xs()
                .text_color(hsla(t.text_secondary))
                .child(format!(
                    "{} · {when}",
                    e.text
                        .clone()
                        .unwrap_or_else(|| "Activity unavailable".into())
                ))
                .into_any_element(),
        }
    }

    fn render_thread(&mut self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let t = tokens(cx);
        let store = self.store.read(cx);
        let name = store.agent_name();
        let now = time::now();
        let Some(thread) = store.thread.clone() else {
            let words = store
                .thread_error
                .clone()
                .unwrap_or_else(|| "Loading thread…".into());
            return agent_view::note("agent-thread-loading", words, cx).into_any_element();
        };
        let changes = store.changes.clone();
        let latest = thread.latest_answer().map(|a| a.id.clone());
        let mut body = div().flex().flex_col().gap_3();
        for e in &thread.entries {
            let el =
                self.render_entry(&thread, e, latest.as_deref() == Some(&e.id), &name, now, cx);
            body = body.child(el);
        }
        if thread.status == Status::Claimed
            && let Some(at) = &thread.claimed_at
        {
            let claimed = time::parse(at).unwrap_or(0);
            let active = thread.entries.iter().any(|e| {
                e.kind == EntryKind::Activity && time::parse(&e.at).unwrap_or(0) >= claimed
            });
            if !active {
                body = body.child(
                    div()
                        .pl_2()
                        .border_l_2()
                        .border_color(hsla(t.border))
                        .text_xs()
                        .text_color(hsla(t.text_secondary))
                        .child(format!(
                            "Picked up · {}",
                            time::relative(at, now).unwrap_or_default()
                        )),
                );
            }
        }
        let answer = thread.latest_answer().cloned();
        let total = changes.as_ref().map_or(0, |c| c.total());
        if let Some(a) = &answer
            && (a.mode == Some(Mode::Change) || total > 0 || self.show_changes)
        {
            let label = if self.show_changes {
                "Hide what changed"
            } else {
                "Show what changed"
            };
            body = body.child(ui::tagged(
                "agent-what-changed",
                ui::button("agent-what-changed", label).on_press(ui::pressed(cx, |this, _, cx| {
                    this.show_changes = !this.show_changes;
                    report::event(
                        cx,
                        "agent_what_changed",
                        serde_json::json!({"shown": this.show_changes}),
                    );
                    cx.notify();
                })),
            ));
            if self.show_changes {
                body = body.child(match &changes {
                    Some(c) => agent_view::what_changed(c, &name, now, cx).into_any_element(),
                    None => agent_view::note("agent-changes-loading", "Loading changes…", cx)
                        .into_any_element(),
                });
            }
        }
        if thread.closed() {
            let words = if thread.status == Status::Expired {
                "This request expired."
            } else {
                "This request was cleared."
            };
            let id = thread.id.clone();
            let sending = self.sending;
            body = body.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .pt_2()
                    .border_t_1()
                    .border_color(hsla(t.border))
                    .child(agent_view::note("agent-closed", words, cx))
                    .child(ui::tagged(
                        "agent-resend",
                        ui::button(
                            "agent-resend",
                            if sending { "Resending…" } else { "Resend" },
                        )
                        .on_press(ui::pressed(cx, move |this, _, cx| {
                            this.resend(id.clone(), cx)
                        })),
                    )),
            );
        }
        if let Some(e) = &self.error {
            body = body.child(agent_view::error_line("agent-panel-error", e.clone(), cx));
        }
        body.into_any_element()
    }

    fn render_follow_up(&mut self, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let t = tokens(cx);
        let thread = self.store.read(cx).thread.clone()?;
        if thread.closed() {
            return None;
        }
        let mode = self.follow_mode.unwrap_or(thread.follow_up_mode());
        let this = cx.entity().downgrade();
        let sending = self.sending;
        Some(
            div()
                .id("agent-follow-up")
                .role(Role::Form)
                .aria_label("Ask a follow-up")
                .flex()
                .flex_col()
                .gap_2()
                .pt_2()
                .border_t_1()
                .border_color(hsla(t.border))
                .child(agent_view::mode_switch(
                    "follow-mode",
                    mode,
                    move |m, _, cx| {
                        this.update(cx, |p, cx| {
                            p.follow_mode = Some(m);
                            cx.notify();
                        })
                        .ok();
                    },
                ))
                .child(
                    div()
                        .flex()
                        .items_end()
                        .gap_2()
                        .child(
                            div().flex_1().min_w_0().child(
                                Textarea::new(&self.follow_up).aria_label("Ask a follow-up"),
                            ),
                        )
                        .child(ui::tagged(
                            "agent-follow-send",
                            ui::command_button(
                                "agent-follow-send",
                                if sending { "Sending…" } else { "Send" },
                                commands::CommandId::Send,
                            )
                            .on_press(ui::pressed(cx, |this, window, cx| {
                                this.send_follow_up(window, cx)
                            })),
                        )),
                )
                .into_any_element(),
        )
    }
}

/// The debug selector of the `ix`th thread in the list (tests).
pub fn thread_selector(ix: usize) -> &'static str {
    const NAMES: [&str; 8] = [
        "agent-thread-0",
        "agent-thread-1",
        "agent-thread-2",
        "agent-thread-3",
        "agent-thread-4",
        "agent-thread-5",
        "agent-thread-6",
        "agent-thread-7",
    ];
    NAMES.get(ix).copied().unwrap_or("agent-thread-more")
}

impl Focusable for AgentPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for AgentPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.window_width = window.viewport_size().width;
        let clamped = self.clamp(self.width);
        self.width = clamped;
        let t = tokens(cx);
        let store = self.store.read(cx);
        let agent = store.agent_name();
        let presence = store
            .summary
            .as_ref()
            .map(|s| words::panel_presence(&s.agent, time::now()))
            .unwrap_or_else(|| "Not connected".into());
        let in_thread = store.open.is_some();
        let focused = self.focus.contains_focused(window, cx);
        let toggle_keys =
            commands::display_keys(commands::spec(commands::CommandId::ToggleAgentPanel).keys);
        let content = if in_thread {
            self.render_thread(cx)
        } else {
            self.render_list(cx)
        };
        let follow_up = if in_thread {
            self.render_follow_up(cx)
        } else {
            None
        };

        div()
            .id("agent-panel-frame")
            .flex()
            .h_full()
            .flex_shrink_0()
            .child(self.render_separator(window, cx))
            .child(
                div()
                    .id("agent-panel")
                    .debug_selector(|| "agent-panel".into())
                    .role(Role::Complementary)
                    .aria_label(format!("{agent} panel"))
                    .track_focus(&self.focus)
                    .tab_stop(true)
                    .w(self.width)
                    .h_full()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .p_4()
                    .bg(hsla(t.raised))
                    .border_2()
                    .border_color(ui::focus_border(focused, cx))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .when(in_thread, |d| {
                                d.child(ui::tagged(
                                    "agent-back",
                                    ui::button("agent-back", "Back")
                                        .accessibility_label("Back to recent threads")
                                        .on_press(ui::pressed(cx, |this, window, cx| {
                                            this.show(None, false, window, cx)
                                        })),
                                ))
                            })
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .child(
                                        ui::heading("agent-heading", 2, agent.clone())
                                            .text_color(hsla(t.agent))
                                            .font_weight(gpui::FontWeight::BOLD),
                                    )
                                    .child(
                                        div()
                                            .id("agent-panel-presence")
                                            .role(Role::Status)
                                            .aria_label(presence.clone())
                                            .text_xs()
                                            .text_color(hsla(t.text_secondary))
                                            .child(presence),
                                    ),
                            )
                            .child(ui::tagged(
                                "agent-panel-close",
                                ui::button("agent-panel-close", "Close")
                                    .tooltip(format!("Hide the panel ({toggle_keys})"))
                                    // Through the shell, which moves the focus out of the
                                    // panel before it goes.
                                    .on_press(|window, cx| {
                                        window.dispatch_action(Box::new(ToggleAgentPanel), cx)
                                    }),
                            )),
                    )
                    .child(
                        div()
                            .id("agent-panel-body")
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .child(content),
                    )
                    .children(follow_up),
            )
    }
}
