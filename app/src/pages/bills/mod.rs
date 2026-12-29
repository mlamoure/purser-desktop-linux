//! Bills & income (issue #11): every scheduled transaction under its account (a transfer under
//! both of its accounts), with the web page's controls: Show status, Detect now, New scheduled
//! transaction (`n`), the suggestions notice, one card per account with View forecast, the table
//! (payee or account, category, repeats, amount, next due, status), each row's ⋯ menu ([`menu`],
//! L59: Show occurrences (`o`), Edit… (`e`), Pause/Resume and End… with a confirmation), the
//! occurrences panel (each occurrence's ⋯ menu: Enter, Override…, Statement…, Reset, Update
//! evidence…, Show certainty, Skip) and the schedule form in a side sheet ([`sheet`]). The words
//! and the logic are in [`crate::bills`].
//!
//! **Keyboard.** The rows (and an open panel's occurrences) are one list: j/k and the arrows,
//! Home/End, Page Up/Down. Enter opens the focused row's ⋯ menu, as on the register (L47, L59);
//! `o` shows or hides its occurrences, `e` edits it, `n` starts a new one; Pause or resume, End
//! and Detect now are also in the palette. Every control is also a button (Tab, pointer); the
//! row's name opens its form.
//!
//! **Live.** The page subscribes to the reads it shows (`/schedules` with the status filter,
//! `/suggestions/counts`, `/accounts`, `/categories`, and an open panel's `/schedules/{id}`);
//! a changed row glows with its previous values struck through ([`crate::bills::glow`]).

mod menu;
mod occurrences;
pub mod sheet;
pub mod widgets;

use crate::agent::api::ApiAnchor;
use crate::appearance::{hsla, tokens};
use crate::bills::api::{self, Account, Schedule};
use crate::bills::form::ScheduleForm;
use crate::bills::glow::{FieldGlows, Fields, NOTICE_WAIT};
use crate::bills::rows::{self, Group, Labels, StatusFilter};
use crate::bills::synthetic::{self, Synthetic};
use crate::bills::{Backend, Failure, dates, with_query};
use crate::commands::{
    AddItem, CommandId, DetectNow, Dismiss, EditItem, EndSchedule, LIST, OpenItem, PauseResume,
    SelectFirst, SelectLast, SelectNext, SelectPageDown, SelectPageUp, SelectPrev, ShowOccurrences,
};
use crate::live::{self, LiveEvent};
use crate::nav::Route;
use crate::pages::Page;
use crate::report;
use crate::shell::agent_panel::{self, Anchor, AskKind};
use crate::shell::state::AppState;
use crate::ui;
use crate::ui::PressExt as _;
use gpui::{
    AccessibleAction, AnyElement, App, Bounds, Context, Entity, FocusHandle, Focusable, Global,
    IntoElement, Pixels, Render, Role, ScrollHandle, SharedString, Task, Window, canvas, div,
    point, prelude::*, px,
};
use gpui_component::Disableable as _;
use gpui_component::button::ButtonVariants as _;
use occurrences::Panel;
use serde_json::Value;
use sheet::{ScheduleSheet, SheetEvent};
use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Instant;
use widgets::{Choice, Opt, badge, error, note, status, tag, was};

/// Send a request through the page's backend and hand the answer back on the UI thread. The
/// synthetic stand-in answers at once; the server's answer comes from the network runtime.
pub(crate) fn send<T: 'static>(
    this: &mut T,
    backend: Backend,
    method: &'static str,
    path: String,
    body: Option<Value>,
    cx: &mut Context<T>,
    done: impl FnOnce(&mut T, Result<Value, Failure>, &mut Context<T>) + 'static,
) {
    match backend {
        Backend::Synthetic(_) => {
            let r = futures::executor::block_on(backend.send(method, path, body));
            done(this, r, cx);
        }
        Backend::Server(_) => {
            let rx = crate::net::spawn(backend.send(method, path, body));
            cx.spawn(async move |weak, cx| {
                let r = rx.recv().await.unwrap_or_else(|e| {
                    Err(Failure {
                        words: e.to_string(),
                        net: None,
                    })
                });
                weak.update(cx, |this, cx| done(this, r, cx)).ok();
            })
            .detach();
        }
    }
}

/// The synthetic stand-in, kept for the life of the app so changes survive leaving the page.
struct SyntheticGlobal(Arc<Mutex<Synthetic>>);
impl Global for SyntheticGlobal {}

fn backend(
    synthetic: bool,
    api: Option<Arc<crate::grant::Grant>>,
    cx: &mut App,
) -> Option<Backend> {
    if synthetic {
        if cx.try_global::<SyntheticGlobal>().is_none() {
            cx.set_global(SyntheticGlobal(Arc::new(Mutex::new(Synthetic::new()))));
        }
        return Some(Backend::Synthetic(cx.global::<SyntheticGlobal>().0.clone()));
    }
    api.map(Backend::Server)
}

/// **The agent seam.** The one place this page builds an agent anchor: a scheduled item, or one
/// of its occurrences, as the server's `schedule_item` anchor.
pub fn agent_anchor(schedule_id: &str, occurrence_date: Option<&str>, label: String) -> Anchor {
    Anchor {
        api: ApiAnchor::ScheduleItem {
            schedule_id: schedule_id.into(),
            occurrence_date: occurrence_date.map(String::from),
            label: Some(label.clone()),
        },
        label,
    }
}

/// **The agent seam's other half:** ask about an anchor (pick mode ended on an opened item).
pub(crate) fn agent_ask(kind: AskKind, anchor: Anchor, window: &mut Window, cx: &mut App) {
    agent_panel::ask(kind, vec![anchor], window, cx);
}

/// The table's columns after the name: (width, narrowest). On a narrow page the columns of words
/// shrink to their narrowest and cut their words short (the row's accessible name keeps them
/// whole), with the name column down to [`NAME_MIN`]; the amount and next due keep their width.
const COLUMNS: [(f32, f32); 5] = [
    (120.0, 56.0),
    (170.0, 80.0),
    (120.0, 76.0),
    (100.0, 76.0),
    (70.0, 52.0),
];
const NAME_MIN: f32 = 120.0;
/// The name column's share before the window's spare width is added: it gives way with the
/// other columns instead of alone, so a payee is not cut short while Category has room (B1).
const NAME_BASIS: f32 = 220.0;
/// The ⋯ button's column at a row's end.
const MORE_W: f32 = 32.0;
const CATEGORY: usize = 0;
const REPEATS: usize = 1;
const AMOUNT: usize = 2;
const DUE: usize = 3;
const STATUS: usize = 4;

/// Column `i` at width `w` (its [`COLUMNS`] width, or the page's measured one). The amount and
/// the next due date keep their measured width, so they are never cut (L52); the columns of
/// words give way (B1).
fn column_w(i: usize, w: f32) -> gpui::Div {
    let (_, min) = COLUMNS[i];
    let d = div().w(px(w)).overflow_hidden();
    if matches!(i, AMOUNT | DUE) {
        d.flex_shrink_0()
    } else {
        d.min_w(px(min)).flex_shrink(1.0)
    }
}

fn name_column() -> gpui::Div {
    div()
        .flex_grow(1.0)
        .flex_shrink(1.0)
        .flex_basis(px(NAME_BASIS))
        .min_w(px(NAME_MIN))
        .overflow_hidden()
}

enum Load {
    Waiting,
    Loading,
    Loaded(Vec<Schedule>),
    Failed(String),
}

/// One entry of the page's list: a schedule row, or an occurrence in the open panel.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Item {
    Schedule { key: String },
    Occurrence { tx: String },
}

/// Which live read an answer is for.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Read {
    Schedules,
    Counts,
    Accounts,
    Categories,
    Detail,
}

pub struct BillsPage {
    /// The page's width as drawn: the form's sheet takes its share of it.
    room: sheet::Room,
    state: Entity<AppState>,
    focus: FocusHandle,
    backend: Option<Backend>,
    filter: StatusFilter,
    status_choice: Choice,
    load: Load,
    accounts: Vec<Account>,
    categories: Vec<Account>,
    suggestions: i64,
    groups: Vec<Group>,
    labels: HashMap<String, Labels>,
    items: Vec<Item>,
    selected: usize,
    panel: Option<Panel>,
    /// The open ⋯ menu of a row or an occurrence.
    menu: Option<menu::Menu>,
    sheet: Option<Entity<ScheduleSheet>>,
    /// End's confirmation: (schedule id, its name as shown).
    confirm_end: Option<(String, String)>,
    confirm_focus: FocusHandle,
    confirm_cancel: FocusHandle,
    confirm_ok: FocusHandle,
    notice: Option<String>,
    error: Option<String>,
    detecting: bool,
    live: Vec<(Read, live::Subscription)>,
    glows: FieldGlows,
    shown: HashMap<String, Fields>,
    glow_task: Option<Task<()>>,
    scroll: ScrollHandle,
    row_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    /// The columns' widths: [`COLUMNS`], with the amount and the next due date measured from the
    /// UI font as the page draws (L52), so a wide font shows them whole where there is room.
    widths: [f32; 5],
    reveal: bool,
    /// The schedule whose form opens once the page has read it ([`Route::EditSchedule`]).
    edit_link: Option<String>,
    /// The row Back comes back to (`Page::restore_view`), selected once it is listed.
    restore_key: Option<Item>,
    categories_read: bool,
    /// New scheduled transaction asked for before the accounts were read: its form opens once
    /// they are, so `n` pressed as the page opens is not lost.
    new_waiting: bool,
}

impl BillsPage {
    pub fn new(state: Entity<AppState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self::open(state, None, window, cx)
    }

    /// The page with one schedule's form opening once the list has been read, as the web's
    /// `?edit=<id>` does: every status is listed, an ended schedule is not edited and one that
    /// is not listed opens nothing.
    pub fn editing(
        state: Entity<AppState>,
        schedule_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::open(state, Some(schedule_id), window, cx)
    }

    fn open(
        state: Entity<AppState>,
        edit_link: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let filter = if edit_link.is_some() {
            StatusFilter::All
        } else {
            StatusFilter::Active
        };
        cx.observe(&state, |this, _, cx| this.maybe_load(cx))
            .detach();
        cx.subscribe(&live::hub(cx), |this, _, ev: &LiveEvent, cx| {
            this.on_live(ev, cx)
        })
        .detach();
        let status_choice = Choice::new(
            StatusFilter::ALL
                .iter()
                .map(|s| Opt::new(s.key(), s.label()))
                .collect(),
            filter.key(),
            false,
            window,
            cx,
            |this: &mut Self, v, _, cx| {
                if let Some(f) = StatusFilter::from_key(&v) {
                    this.set_filter(f, cx);
                }
            },
        );
        let mut this = BillsPage {
            room: Default::default(),
            state,
            focus: cx.focus_handle().tab_stop(true),
            backend: None,
            filter,
            status_choice,
            load: Load::Waiting,
            accounts: Vec::new(),
            categories: Vec::new(),
            suggestions: 0,
            groups: Vec::new(),
            labels: HashMap::new(),
            items: Vec::new(),
            selected: 0,
            panel: None,
            menu: None,
            sheet: None,
            confirm_end: None,
            confirm_focus: cx.focus_handle(),
            confirm_cancel: cx.focus_handle().tab_stop(true),
            confirm_ok: cx.focus_handle().tab_stop(true),
            notice: None,
            error: None,
            detecting: false,
            live: Vec::new(),
            glows: FieldGlows::default(),
            shown: HashMap::new(),
            glow_task: None,
            scroll: ScrollHandle::new(),
            row_bounds: Rc::default(),
            widths: COLUMNS.map(|(w, _)| w),
            reveal: false,
            edit_link,
            restore_key: None,
            new_waiting: false,
            categories_read: false,
        };
        this.maybe_load(cx);
        this
    }

    // ---- reads -------------------------------------------------------------------------------

    fn maybe_load(&mut self, cx: &mut Context<Self>) {
        if !matches!(self.load, Load::Waiting) {
            return;
        }
        let (synthetic, api) = {
            let s = self.state.read(cx);
            (s.config.synthetic, s.api.clone())
        };
        let Some(backend) = backend(synthetic, api, cx) else {
            return;
        };
        let server = matches!(backend, Backend::Server(_));
        self.backend = Some(backend);
        self.load = Load::Loading;
        if server {
            self.subscribe(cx);
        }
        self.reload(cx);
    }

    fn accounts_path() -> String {
        with_query(
            "/accounts",
            &[
                ("include_balances", "false"),
                ("include_hidden", "true"),
                ("include_closed", "true"),
            ],
        )
    }

    fn schedules_path(&self) -> String {
        with_query("/schedules", &self.filter.query())
    }

    fn subscribe(&mut self, cx: &mut Context<Self>) {
        let q = |pairs: &[(&str, &str)]| live::protocol::query(pairs);
        self.live = vec![
            (
                Read::Schedules,
                live::subscribe(cx, "bills-schedules", "/schedules", q(&self.filter.query())),
            ),
            (
                Read::Counts,
                live::subscribe(cx, "bills-counts", "/suggestions/counts", q(&[])),
            ),
            (
                Read::Accounts,
                live::subscribe(
                    cx,
                    "bills-accounts",
                    "/accounts",
                    q(&[
                        ("include_balances", "false"),
                        ("include_hidden", "true"),
                        ("include_closed", "true"),
                    ]),
                ),
            ),
            (
                Read::Categories,
                live::subscribe(cx, "bills-categories", "/categories", q(&[])),
            ),
        ];
    }

    /// Read everything the page shows (after a write, too: the web page invalidates the same).
    fn reload(&mut self, cx: &mut Context<Self>) {
        let Some(b) = self.backend.clone() else {
            return;
        };
        send(
            self,
            b.clone(),
            "GET",
            Self::accounts_path(),
            None,
            cx,
            |this, r, cx| match r {
                Ok(v) => this.accounts_answer(&v, cx),
                Err(e) => {
                    this.new_waiting = false;
                    this.failed(e, cx);
                }
            },
        );
        send(
            self,
            b.clone(),
            "GET",
            "/categories".into(),
            None,
            cx,
            |this, r, cx| {
                if let Ok(v) = r {
                    this.categories_answer(&v, cx);
                }
            },
        );
        send(
            self,
            b.clone(),
            "GET",
            "/suggestions/counts".into(),
            None,
            cx,
            |this, r, cx| {
                if let Ok(v) = r {
                    this.counts_answer(&v, cx);
                }
            },
        );
        let path = self.schedules_path();
        let filter = self.filter;
        send(self, b, "GET", path, None, cx, move |this, r, cx| {
            if this.filter != filter {
                return;
            }
            match r {
                Ok(v) => this.schedules_answer(&v, false, cx),
                Err(e) => {
                    this.load = Load::Failed(e.words.clone());
                    this.failed(e, cx);
                }
            }
        });
        self.reload_panel(cx);
    }

    fn failed(&mut self, e: Failure, cx: &mut Context<Self>) {
        if let Some(net) = &e.net {
            let net = net.clone();
            self.state.update(cx, |s, cx| s.request_failed(&net, cx));
        }
        cx.notify();
    }

    fn accounts_answer(&mut self, v: &Value, cx: &mut Context<Self>) {
        if let Some(a) = api::list::<Account>(v)
            && a != self.accounts
        {
            self.accounts = a;
            self.rebuild(false, cx);
        }
        // With no account to schedule on, a waiting New scheduled transaction is spent.
        if self.accounts.is_empty() {
            self.new_waiting = false;
        }
    }

    fn categories_answer(&mut self, v: &Value, cx: &mut Context<Self>) {
        self.categories_read = true;
        if let Some(c) = api::list::<Account>(v)
            && c != self.categories
        {
            self.categories = c;
            self.rebuild(false, cx);
        }
    }

    fn counts_answer(&mut self, v: &Value, cx: &mut Context<Self>) {
        if let Ok(c) = serde_json::from_value::<api::SuggestionCounts>(v.clone()) {
            self.suggestions = c.total;
            cx.notify();
        }
    }

    fn schedules_answer(&mut self, v: &Value, glow: bool, cx: &mut Context<Self>) {
        let Some(list) = api::list::<Schedule>(v) else {
            self.load = Load::Failed("The scheduled transactions could not be read.".into());
            cx.notify();
            return;
        };
        let first = !matches!(self.load, Load::Loaded(_));
        self.load = Load::Loaded(list);
        self.rebuild(glow, cx);
        if first {
            report::event(
                cx,
                "bills_loaded",
                serde_json::json!({"status": self.filter.key(), "groups": self.groups.len(),
                    "rows": self.labels.len(), "schedules": self.schedules().len()}),
            );
        }
    }

    fn schedules(&self) -> &[Schedule] {
        match &self.load {
            Load::Loaded(s) => s,
            _ => &[],
        }
    }

    /// Regroup and relabel; glow what a live update changed.
    fn rebuild(&mut self, glow: bool, cx: &mut Context<Self>) {
        let real: Vec<Account> = self
            .accounts
            .iter()
            .filter(|a| !a.is_virtual)
            .cloned()
            .collect();
        self.groups = rows::group_by_account(self.schedules(), &real);
        let mut labels = HashMap::new();
        for g in &self.groups {
            for r in &g.rows {
                labels.insert(
                    r.key(&g.account.id),
                    rows::labels(r, &g.account.name, &self.categories),
                );
            }
        }
        let fields: HashMap<String, Fields> = labels
            .iter()
            .map(|(k, l): (&String, &Labels)| {
                (
                    k.clone(),
                    l.fields()
                        .iter()
                        .map(|(n, v)| (*n, v.to_string()))
                        .collect(),
                )
            })
            .collect();
        if glow {
            let now = Instant::now();
            let lit = self.glows.update(&self.shown, &fields, now);
            let by_agent: Vec<&String> = lit
                .iter()
                .filter(|k| self.glows.get(k, now).is_some_and(|(g, _)| g.by_agent))
                .collect();
            report::event(
                cx,
                "bills_live",
                serde_json::json!({"kind": "schedules", "glowing": lit, "by_agent": by_agent,
                    "rows": fields.len()}),
            );
            self.glow_started(cx);
        }
        self.shown = fields;
        self.labels = labels;
        self.rebuild_items();
        cx.notify();
    }

    fn rebuild_items(&mut self) {
        let current = self.items.get(self.selected).cloned();
        let mut items = Vec::new();
        for g in &self.groups {
            for r in &g.rows {
                let key = r.key(&g.account.id);
                items.push(Item::Schedule { key: key.clone() });
                if let Some(p) = &self.panel
                    && p.key == key
                {
                    items.extend(p.instances().iter().map(|i| Item::Occurrence {
                        tx: i.transaction_id.clone(),
                    }));
                }
            }
        }
        self.items = items;
        let wanted = self.restore_key.clone().or(current);
        if let Some(c) = wanted
            && let Some(ix) = self.items.iter().position(|i| *i == c)
        {
            self.selected = ix;
            self.restore_key = None;
        }
        self.selected = self.selected.min(self.items.len().saturating_sub(1));
        // An open menu follows its item's data (an override's answer pins the occurrence, so
        // Reset joins its menu).
        self.refresh_menu();
    }

    fn set_filter(&mut self, f: StatusFilter, cx: &mut Context<Self>) {
        if f == self.filter {
            return;
        }
        self.filter = f;
        report::event(cx, "bills_filter", serde_json::json!({"status": f.key()}));
        if let Some(ix) = self.live.iter().position(|(r, _)| *r == Read::Schedules) {
            self.live[ix] = (
                Read::Schedules,
                live::subscribe(
                    cx,
                    "bills-schedules",
                    "/schedules",
                    live::protocol::query(&f.query()),
                ),
            );
        }
        self.load = Load::Loading;
        self.reload(cx);
        cx.notify();
    }

    // ---- live --------------------------------------------------------------------------------

    fn on_live(&mut self, ev: &LiveEvent, cx: &mut Context<Self>) {
        match ev {
            LiveEvent::Answer {
                id,
                status,
                body,
                first,
            } => {
                let read = self
                    .live
                    .iter()
                    .find(|(_, s)| s.id() == id)
                    .map(|(r, _)| *r)
                    .or_else(|| {
                        self.panel
                            .as_ref()
                            .and_then(|p| p.live.as_ref())
                            .filter(|s| s.id() == id)
                            .map(|_| Read::Detail)
                    });
                let Some(read) = read else { return };
                if *status != 200 {
                    report::event(
                        cx,
                        "bills_live_failed",
                        serde_json::json!({"read": format!("{read:?}"), "status": status}),
                    );
                    return;
                }
                match read {
                    Read::Schedules => self.schedules_answer(body, !first, cx),
                    Read::Counts => self.counts_answer(body, cx),
                    Read::Accounts => self.accounts_answer(body, cx),
                    Read::Categories => self.categories_answer(body, cx),
                    Read::Detail => self.detail_answer(body, !first, cx),
                }
            }
            LiveEvent::Changed(c) if !self.live.is_empty() => {
                // A schedule is listed under each of its accounts: name every row it has.
                let mut rows_c = c.clone();
                rows_c.entities = c
                    .entities
                    .iter()
                    .filter(|e| e.kind == "schedule")
                    .flat_map(|e| {
                        self.labels
                            .keys()
                            .filter(|k| k.ends_with(&format!(":{}", e.id)))
                            .map(|k| live::protocol::Entity {
                                kind: "schedule".into(),
                                id: k.clone(),
                            })
                            .collect::<Vec<_>>()
                    })
                    .collect();
                let now = Instant::now();
                self.glows.notice(&rows_c, &["schedule"], now);
                if let Some(p) = &mut self.panel {
                    p.glows.notice(c, &["transaction"], now);
                }
                self.glow_task = Some(cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(NOTICE_WAIT).await;
                    this.update(cx, |this, cx| this.settle(cx)).ok();
                }));
            }
            _ => {}
        }
    }

    fn settle(&mut self, cx: &mut Context<Self>) {
        let now = Instant::now();
        let keys: Vec<String> = self.labels.keys().cloned().collect();
        let mut lit = self.glows.settle(&|id| keys.iter().any(|k| k == id), now);
        if let Some(p) = &mut self.panel {
            let txs: Vec<String> = p
                .instances()
                .iter()
                .map(|i| i.transaction_id.clone())
                .collect();
            lit.extend(p.glows.settle(&|id| txs.iter().any(|t| t == id), now));
        }
        if !lit.is_empty() {
            report::event(
                cx,
                "bills_live",
                serde_json::json!({"kind": "notice", "glowing": lit}),
            );
            self.glow_started(cx);
            cx.notify();
        }
    }

    /// Redraw once a glow has faded (reduced motion draws a steady tint, without frames).
    fn glow_started(&mut self, cx: &mut Context<Self>) {
        self.glow_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(crate::bills::glow::GLOW + std::time::Duration::from_millis(50))
                .await;
            this.update(cx, |this, cx| {
                this.glows.prune(Instant::now());
                if let Some(p) = &mut this.panel {
                    p.glows.prune(Instant::now());
                }
                cx.notify();
            })
            .ok();
        }));
    }

    // ---- the list ----------------------------------------------------------------------------

    fn select(&mut self, ix: usize, cx: &mut Context<Self>) {
        if self.items.is_empty() {
            return;
        }
        self.selected = ix.min(self.items.len() - 1);
        self.reveal = true;
        cx.notify();
    }

    fn select_key(&mut self, item: &Item, cx: &mut Context<Self>) {
        if let Some(ix) = self.items.iter().position(|i| i == item) {
            self.select(ix, cx);
        }
    }

    /// The row (account, row) for a key.
    fn row(&self, key: &str) -> Option<(&Group, &rows::Row)> {
        self.groups.iter().find_map(|g| {
            g.rows
                .iter()
                .find(|r| r.key(&g.account.id) == key)
                .map(|r| (g, r))
        })
    }

    /// The schedule row the focus is on, or the one whose occurrence it is on.
    fn focused_key(&self) -> Option<String> {
        match self.items.get(self.selected)? {
            Item::Schedule { key } => Some(key.clone()),
            Item::Occurrence { .. } => self.panel.as_ref().map(|p| p.key.clone()),
        }
    }

    /// What the row `key` is called on the page. Its occurrences and its form are named the
    /// same, never by the schedule's stored name (server decision 229).
    fn who(&self, key: &str) -> &str {
        self.labels
            .get(key)
            .map_or("scheduled transaction", |l| &l.who)
    }

    fn item_anchor(&self, item: &Item) -> Option<Anchor> {
        match item {
            Item::Schedule { key } => {
                let (_, r) = self.row(key)?;
                let who = self.who(key);
                Some(agent_anchor(
                    &r.schedule.id,
                    None,
                    format!("Scheduled item · {who}"),
                ))
            }
            Item::Occurrence { tx } => {
                let p = self.panel.as_ref()?;
                let i = p.instances().iter().find(|i| &i.transaction_id == tx)?;
                Some(agent_anchor(
                    &p.schedule_id,
                    i.occurrence_date.as_deref(),
                    format!(
                        "Scheduled item · {} · {}",
                        self.who(&p.key),
                        dates::format_date(Some(&i.date))
                    ),
                ))
            }
        }
    }

    /// Enter on an item (or a click in pick mode): pick mode asks about it; otherwise its ⋯ menu
    /// opens, as Enter on a register row does (L47, L59).
    fn open_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = self.items.get(self.selected).cloned() else {
            return;
        };
        if let Some(kind) = agent_panel::take_pick(cx) {
            if let Some(a) = self.item_anchor(&item) {
                agent_ask(kind, a, window, cx);
            }
            return;
        }
        if let Some(a) = self.item_anchor(&item) {
            report::event(
                cx,
                "item_opened",
                serde_json::json!({"page": "bills", "item": a.label}),
            );
        }
        self.open_menu(self.selected, window, cx);
    }

    // ---- row actions -------------------------------------------------------------------------

    fn act(&mut self, schedule_id: String, verb: &'static str, cx: &mut Context<Self>) {
        let Some(b) = self.backend.clone() else {
            return;
        };
        self.error = None;
        send(
            self,
            b,
            "POST",
            format!("/schedules/{schedule_id}/{verb}"),
            None,
            cx,
            move |this, r, cx| {
                report::event(
                    cx,
                    "bills_action",
                    serde_json::json!({"verb": verb, "schedule": schedule_id, "ok": r.is_ok(),
                        "error": r.as_ref().err().map(|e| e.words.clone())}),
                );
                match r {
                    Ok(_) => this.reload(cx),
                    Err(e) => {
                        this.error = Some(e.words.clone());
                        this.failed(e, cx);
                    }
                }
            },
        );
    }

    fn pause_resume(&mut self, cx: &mut Context<Self>) {
        let Some((_, r)) = self.focused_key().and_then(|k| self.row(&k)) else {
            return;
        };
        let (id, status) = (r.schedule.id.clone(), r.schedule.status.clone());
        match status.as_str() {
            "active" => self.act(id, "pause", cx),
            "paused" => self.act(id, "resume", cx),
            _ => {}
        }
    }

    /// End asks first ("End X? This is permanent; history stays.").
    fn ask_end(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some((_, r)) = self.row(key) else { return };
        if r.schedule.status == "ended" {
            return;
        }
        let who = self
            .labels
            .get(key)
            .map(|l| l.who.clone())
            .unwrap_or_default();
        self.confirm_end = Some((r.schedule.id.clone(), who));
        // Cancel has the focus (the safe choice); Tab reaches End.
        window.focus(&self.confirm_cancel, cx);
        report::event(cx, "bills_confirm", serde_json::json!({"open": true}));
        cx.notify();
    }

    fn end_confirmed(&mut self, yes: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some((id, _)) = self.confirm_end.take() else {
            return;
        };
        report::event(
            cx,
            "bills_confirm",
            serde_json::json!({"open": false, "ended": yes}),
        );
        window.focus(&self.focus, cx);
        if yes {
            self.act(id, "end", cx);
        }
        cx.notify();
    }

    fn detect(&mut self, cx: &mut Context<Self>) {
        let Some(b) = self.backend.clone() else {
            return;
        };
        if self.detecting {
            return;
        }
        self.detecting = true;
        self.error = None;
        send(
            self,
            b,
            "POST",
            "/schedules/detect".into(),
            None,
            cx,
            |this, r, cx| {
                this.detecting = false;
                match r {
                    Ok(v) => {
                        let d: api::DetectResult = serde_json::from_value(v).unwrap_or_default();
                        this.notice = Some(format!(
                            "Detection found {} new suggestion{} and refreshed {}.",
                            d.created,
                            if d.created == 1 { "" } else { "s" },
                            d.refreshed
                        ));
                        report::event(
                            cx,
                            "bills_detect",
                            serde_json::json!({"created": d.created, "refreshed": d.refreshed}),
                        );
                        this.reload(cx);
                    }
                    Err(e) => {
                        this.error = Some(e.words.clone());
                        this.failed(e, cx);
                    }
                }
                cx.notify();
            },
        );
        cx.notify();
    }

    // ---- the form sheet ----------------------------------------------------------------------

    /// The form: a new scheduled transaction, or an edit of one, named as the row it is opened
    /// from.
    fn open_sheet(
        &mut self,
        existing: Option<(Schedule, String)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(b) = self.backend.clone() else {
            return;
        };
        if self.accounts.is_empty() {
            return;
        }
        let (existing, name) = existing.unzip();
        // A new scheduled transaction starts on the first open account listed.
        let default_account = self
            .groups
            .iter()
            .find(|g| g.account.closed_at.is_none())
            .map(|g| g.account.path.clone())
            .or_else(|| {
                self.accounts
                    .iter()
                    .find(|a| !a.is_virtual && a.closed_at.is_none())
                    .map(|a| a.path.clone())
            });
        let account_path = match &existing {
            Some(e) => self
                .accounts
                .iter()
                .find(|a| a.id == e.account_id)
                .map(|a| a.path.clone()),
            None => default_account,
        };
        let today = if matches!(b, Backend::Synthetic(_)) {
            synthetic::TODAY.to_string()
        } else {
            dates::today()
        };
        let mut form = ScheduleForm::new(
            &self.accounts,
            existing.as_ref(),
            account_path.as_deref(),
            &today,
        );
        if let Some(name) = name {
            form.name = name;
        }
        let (accounts, categories) = (self.accounts.clone(), self.categories.clone());
        let room = self.room.clone();
        let sheet =
            cx.new(|cx| ScheduleSheet::new(form, b, accounts, categories, room, window, cx));
        cx.subscribe_in(
            &sheet,
            window,
            |this, _, ev: &SheetEvent, window, cx| match ev {
                SheetEvent::Saved { created } => {
                    this.close_sheet(window, cx);
                    this.notice = Some(if *created {
                        "Scheduled transaction created.".into()
                    } else {
                        "Scheduled transaction saved.".into()
                    });
                    this.reload(cx);
                }
                SheetEvent::Cancelled => this.close_sheet(window, cx),
                SheetEvent::Failed(e) => this.failed(e.clone(), cx),
            },
        )
        .detach();
        report::event(
            cx,
            "bills_sheet",
            serde_json::json!({"open": if existing.is_some() { "edit" } else { "new" }}),
        );
        let s = sheet.clone();
        window.defer(cx, move |window, cx| {
            s.update(cx, |s, cx| s.focus_first(window, cx))
        });
        self.sheet = Some(sheet);
        cx.notify();
    }

    fn close_sheet(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.sheet.take().is_some() {
            report::event(cx, "bills_sheet", serde_json::json!({"open": null}));
            window.focus(&self.focus, cx);
            cx.notify();
        }
    }

    fn new_schedule(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.accounts.is_empty() && self.backend.is_some() {
            self.new_waiting = true;
            report::event(cx, "bills_new_waiting", serde_json::json!({}));
            return;
        }
        self.open_sheet(None, window, cx);
    }

    fn edit(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some((_, r)) = self.row(key) else { return };
        if r.schedule.status == "ended" {
            return;
        }
        let (s, name) = (r.schedule.clone(), self.who(key).to_string());
        self.open_sheet(Some((s, name)), window, cx);
    }

    /// Open the linked schedule's form ([`Route::EditSchedule`]) once the schedules, accounts
    /// and categories have been read; then the link is spent either way, so the form does not
    /// reopen after the person closed it.
    fn follow_edit_link(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.edit_link.is_none()
            || !matches!(self.load, Load::Loaded(_))
            || self.accounts.is_empty()
            || !self.categories_read
        {
            return;
        }
        let Some(id) = self.edit_link.take() else {
            return;
        };
        // A transfer is listed under both accounts: its own account's row is the one focused.
        let key = self
            .groups
            .iter()
            .flat_map(|g| g.rows.iter().map(move |r| (g, r)))
            .filter(|(_, r)| r.schedule.id == id)
            .max_by_key(|(g, r)| g.account.id == r.schedule.account_id)
            .map(|(g, r)| (r.key(&g.account.id), r.schedule.status == "ended"));
        let listed = key.is_some();
        let opened = match key {
            Some((key, ended)) => {
                self.select_key(&Item::Schedule { key: key.clone() }, cx);
                if !ended {
                    self.edit(&key, window, cx);
                }
                !ended
            }
            None => false,
        };
        report::event(
            cx,
            "bills_edit_link",
            serde_json::json!({"schedule": id, "listed": listed, "opened": opened}),
        );
    }

    /// Choose Show status as the choice does (the walkthroughs; the suite uses the choice).
    pub fn choose_status(&mut self, key: &str, cx: &mut Context<Self>) {
        if let Some(f) = StatusFilter::from_key(key) {
            self.set_filter(f, cx);
        }
    }

    /// Which of End's confirmation buttons has the focus: "cancel", "end" or none (tests).
    pub fn confirm_focus(&self, window: &Window) -> Option<&'static str> {
        if self.confirm_cancel.is_focused(window) {
            Some("cancel")
        } else if self.confirm_ok.is_focused(window) {
            Some("end")
        } else {
            None
        }
    }

    /// Make the synthetic stand-in a server of the release before "Spending so far" (tests).
    pub fn synthetic_without_spending_so_far(&self) {
        if let Some(Backend::Synthetic(s)) = &self.backend
            && let Ok(mut s) = s.lock()
        {
            s.no_cycle_to_date = true;
        }
    }

    /// The form sheet, while it is open (tests).
    pub fn sheet(&self) -> Option<&Entity<ScheduleSheet>> {
        self.sheet.as_ref()
    }

    /// The rows as shown: (key, accessible name), in order (tests and the report).
    pub fn row_names(&self) -> Vec<(String, String)> {
        self.groups
            .iter()
            .flat_map(|g| g.rows.iter().map(move |r| r.key(&g.account.id)))
            .filter_map(|k| self.labels.get(&k).map(|l| (k.clone(), l.spoken())))
            .collect()
    }

    /// The focused item's key (tests).
    pub fn focused(&self) -> Option<String> {
        self.items.get(self.selected).map(|i| match i {
            Item::Schedule { key } => key.clone(),
            Item::Occurrence { tx } => tx.clone(),
        })
    }

    // ---- page commands -----------------------------------------------------------------------

    fn blocked(&self) -> bool {
        self.sheet.is_some() || self.confirm_end.is_some() || self.menu.is_some()
    }

    fn on_occurrences(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.blocked() {
            return;
        }
        if let Some(k) = self.focused_key() {
            self.toggle_occurrences(&k, window, cx);
        }
    }

    fn on_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.blocked() {
            return;
        }
        if let Some(k) = self.focused_key() {
            self.edit(&k, window, cx);
        }
    }

    fn on_end(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.blocked() {
            return;
        }
        if let Some(k) = self.focused_key() {
            self.ask_end(&k, window, cx);
        }
    }

    // ---- drawing -----------------------------------------------------------------------------

    fn header(&self, cx: &mut Context<Self>) -> impl IntoElement {
        // The page header (§17.4): Back and Forward, the title, Show status as its fact, Detect
        // now beside the one main action.
        crate::kit::page_header::PageHeader::new("Bills & income")
            .fact_el(
                tag(
                    "bills-status",
                    self.status_choice
                        .element("bills-status", "Show status", false),
                )
                .w(px(130.0)),
            )
            .menu(tag(
                "bills-detect",
                ui::command_button("bills-detect", "Detect now", CommandId::DetectNow)
                    .outline()
                    .disabled(self.detecting)
                    .on_press(ui::pressed(cx, |this, _, cx| {
                        if !this.detecting {
                            this.detect(cx)
                        }
                    })),
            ))
            .action(tag(
                "page-add",
                ui::command_button("page-add", "New scheduled transaction", CommandId::AddItem)
                    .primary()
                    .on_press(ui::pressed(cx, |this, w, cx| this.new_schedule(w, cx))),
            ))
    }

    fn notices(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut out = Vec::new();
        if self.suggestions > 0 {
            let n = self.suggestions;
            let words = format!(
                "{n} suggestion{} a decision on the",
                if n == 1 { " awaits" } else { "s await" }
            );
            out.push(
                div()
                    .id("bills-suggestions")
                    .debug_selector(|| "bills-suggestions".into())
                    .role(Role::Status)
                    .aria_label(format!("{words} Needs attention page."))
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_1()
                    .text_sm()
                    .child(note(words, cx))
                    .child(tag(
                        "bills-attention-link",
                        ui::button("bills-attention-link", "Needs attention")
                            .link()
                            .on_press(|w, cx| {
                                crate::shell::navigate(
                                    Route::NeedsAttention { type_key: None },
                                    w,
                                    cx,
                                )
                            }),
                    ))
                    .child(note("page.", cx))
                    .into_any_element(),
            );
        }
        if let Some(n) = &self.notice {
            out.push(status("bills-notice", n.clone(), cx));
        }
        if let Some(e) = &self.error {
            out.push(error("bills-error", e.clone(), cx));
        }
        out
    }

    fn column(&self, i: usize) -> gpui::Div {
        column_w(i, self.widths[i])
    }

    fn table_header(&self, cx: &App) -> impl IntoElement {
        let t = tokens(cx);
        div()
            .flex()
            .gap_2()
            .px_2()
            .py_1()
            .text_xs()
            .text_color(hsla(t.text_secondary))
            .child(name_column().truncate().child("Payee or account"))
            .child(self.column(CATEGORY).truncate().child("Category"))
            .child(self.column(REPEATS).truncate().child("Repeats"))
            .child(self.column(AMOUNT).flex().justify_end().child("Amount"))
            .child(self.column(DUE).truncate().child("Next due"))
            .child(self.column(STATUS).truncate().child("Status"))
            .child(div().w(px(MORE_W)).flex_shrink_0())
    }

    fn render_row(
        &self,
        ix: usize,
        g: &Group,
        r: &rows::Row,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = tokens(cx);
        let key = r.key(&g.account.id);
        let Some(l) = self.labels.get(&key) else {
            return div().into_any_element();
        };
        let s = &r.schedule;
        let selected = ix == self.selected;
        let focused = selected && self.focus.contains_focused(window, cx);
        let now = Instant::now();
        let reduced = crate::appearance::Appearance::global(cx).reduced_motion;
        let glow = self.glows.get(&key, now);
        let agent = agent_panel::agent_name(cx);
        let tint =
            glow.map(|(_, k)| hsla(t.accent).opacity(if reduced { 0.22 } else { 0.10 + 0.30 * k }));
        let prev = |f: &str| glow.and_then(|(g, _)| g.previous(f).map(String::from));
        let mut spoken = l.spoken();
        if let Some((g, _)) = glow {
            spoken.push_str(&format!(", {}", g.spoken(&agent)));
        }
        let by_agent = glow.is_some_and(|(g, _)| g.by_agent);
        let ended = s.status == "ended";
        let n = self.items.len();
        let k1 = key.clone();
        // The row's own actions are in its ⋯ menu at the row's end (L59).
        let more = self.more_button(Item::Schedule { key: key.clone() }, &l.who, cx);
        let cell = |i: usize, text: String, old: Option<String>, cx: &App| {
            self.column(i)
                .flex()
                .flex_col()
                .children(was(old.as_deref(), cx))
                .child(div().truncate().child(text))
        };
        let bounds = self.row_bounds.clone();
        let row = div()
            .id(SharedString::from(format!("bills-row-{key}")))
            .role(Role::ListBoxOption)
            .aria_label(spoken)
            .aria_position_in_set(ix + 1)
            .aria_size_of_set(n)
            .aria_selected(selected)
            .when(selected, |d| d.aria_active_descendant())
            .debug_selector({
                let k = key.clone();
                move || format!("bills-row-{k}")
            })
            .relative()
            .flex()
            .flex_col()
            .gap_1()
            .px_2()
            .py_1()
            .rounded_md()
            .border_1()
            .border_color(if focused {
                hsla(t.accent)
            } else {
                gpui::transparent_black()
            })
            .when(selected, |d| d.bg(hsla(t.selected_row)))
            .when_some(tint, |d, c| d.bg(c))
            .on_a11y_action(AccessibleAction::Focus, {
                let this = cx.entity().downgrade();
                move |_, window, cx| {
                    this.update(cx, |this, cx| {
                        window.focus(&this.focus, cx);
                        this.select(ix, cx);
                    })
                    .ok();
                }
            })
            .when(selected, |d| {
                d.child(
                    canvas(move |b, _, _| bounds.set(Some(b)), |_, _, _, _| {})
                        .absolute()
                        .size_full(),
                )
            })
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap_2()
                    .child(
                        div()
                            .id(SharedString::from(format!("bills-cells-{key}")))
                            .debug_selector({
                                let k = key.clone();
                                move || format!("bills-cells-{k}")
                            })
                            .on_press(ui::pressed(cx, move |this, window, cx| {
                                window.focus(&this.focus, cx);
                                this.select(ix, cx);
                                if agent_panel::picking(cx).is_some() {
                                    this.open_selected(window, cx);
                                }
                            }))
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .gap_2()
                            .items_start()
                            .text_sm()
                            .child(
                                name_column()
                                    .flex()
                                    .flex_col()
                                    .children(was(prev("who").as_deref(), cx))
                                    .child(if ended {
                                        div()
                                            .truncate()
                                            .font_weight(gpui::FontWeight::MEDIUM)
                                            .child(l.who.clone())
                                            .into_any_element()
                                    } else {
                                        // The name starts at the column's left edge and
                                        // ends in an ellipsis where it is too long (B1).
                                        tag(
                                            format!("bills-name-{key}"),
                                            ui::button(format!("bills-name-{key}"), l.who.clone())
                                                .link()
                                                .flex_shrink(1.0)
                                                .min_w_0()
                                                .debug_selector({
                                                    let k = key.clone();
                                                    move || format!("bills-name-label-{k}")
                                                })
                                                .accessibility_label(format!("Edit {}", l.who))
                                                .on_press(ui::pressed(cx, move |this, w, cx| {
                                                    if agent_panel::picking(cx).is_none() {
                                                        this.edit(&k1, w, cx)
                                                    }
                                                })),
                                        )
                                        .flex()
                                        .min_w_0()
                                        .into_any_element()
                                    })
                                    .when(by_agent, |d| {
                                        d.child(div().flex().child(badge(
                                            agent.clone(),
                                            t.agent,
                                            cx,
                                        )))
                                    }),
                            )
                            .child({
                                // A long category ends in an ellipsis; its whole name is its
                                // tooltip (and in the row's spoken name).
                                let whole = l.category.clone();
                                cell(CATEGORY, l.category.clone(), prev("category"), cx)
                                    .id(SharedString::from(format!("bills-category-{key}")))
                                    .text_color(hsla(t.text_secondary))
                                    .when(!whole.is_empty(), |d| {
                                        d.tooltip(move |w, cx| {
                                            gpui_component::tooltip::Tooltip::new(whole.clone())
                                                .build(w, cx)
                                        })
                                    })
                            })
                            .child(cell(REPEATS, l.cadence.clone(), prev("cadence"), cx))
                            .child(
                                self.column(AMOUNT)
                                    .id(SharedString::from(format!("bills-amount-{key}")))
                                    .flex()
                                    .flex_col()
                                    .items_end()
                                    .children(was(prev("amount").as_deref(), cx))
                                    .child(
                                        div()
                                            .text_color(hsla(if l.estimated {
                                                t.text_secondary
                                            } else if rows::sign(s.amount.as_deref().unwrap_or("0"))
                                                * if r.mirror { -1 } else { 1 }
                                                < 0
                                            {
                                                t.negative
                                            } else {
                                                t.positive
                                            }))
                                            .child(l.amount.clone()),
                                    )
                                    .when_some(l.amount_title.clone(), |d, title| {
                                        d.tooltip(move |w, cx| {
                                            gpui_component::tooltip::Tooltip::new(title.clone())
                                                .build(w, cx)
                                        })
                                    }),
                            )
                            .child(cell(DUE, l.due.clone(), prev("due"), cx))
                            .child(
                                self.column(STATUS)
                                    .flex()
                                    .flex_col()
                                    .children(was(prev("status").as_deref(), cx))
                                    .child(div().flex().child(crate::kit::controls::state_pill(
                                        crate::kit::values::humanize(&s.status),
                                        crate::kit::controls::Tone::of(&s.status),
                                        cx,
                                    ))),
                            ),
                    )
                    .child(
                        div()
                            .w(px(MORE_W))
                            .flex_shrink_0()
                            .flex()
                            .justify_end()
                            .child(more),
                    ),
            );
        let mut out = div().flex().flex_col().child(row);
        if let Some(p) = self.panel.as_ref().filter(|p| p.key == key) {
            out = out.child(self.render_panel(p, window, cx));
        }
        out.into_any_element()
    }

    fn render_confirm(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (_, who) = self.confirm_end.as_ref()?;
        let t = tokens(cx);
        let words = format!("End {who}? This is permanent; history stays.");
        Some(
            div()
                .id("bills-confirm-scrim")
                .absolute()
                .inset_0()
                .flex()
                .justify_center()
                .items_start()
                .pt(px(120.0))
                .bg(gpui::hsla(0.0, 0.0, 0.0, 0.35))
                .on_click(cx.listener(|this, _, w, cx| this.end_confirmed(false, w, cx)))
                .child(
                    div()
                        .id("bills-confirm")
                        .role(Role::AlertDialog)
                        .aria_label(words.clone())
                        .track_focus(&self.confirm_focus)
                        .on_action(
                            cx.listener(|this, _: &Dismiss, w, cx| {
                                this.end_confirmed(false, w, cx)
                            }),
                        )
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .w(px(420.0))
                        .p_4()
                        .flex()
                        .flex_col()
                        .gap_3()
                        .rounded_md()
                        .border_1()
                        .border_color(hsla(t.border))
                        .bg(hsla(t.raised))
                        .child(div().child(words))
                        .child(
                            div()
                                .flex()
                                .gap_2()
                                .justify_end()
                                .child(tag(
                                    "bills-confirm-cancel",
                                    ui::button("bills-confirm-cancel", "Cancel")
                                        .track_focus(&self.confirm_cancel)
                                        .on_press(ui::pressed(cx, |this, w, cx| {
                                            this.end_confirmed(false, w, cx)
                                        })),
                                ))
                                .child(tag(
                                    "bills-confirm-end",
                                    ui::button("bills-confirm-end", "End")
                                        .track_focus(&self.confirm_ok)
                                        .danger()
                                        .on_press(ui::pressed(cx, |this, w, cx| {
                                            this.end_confirmed(true, w, cx)
                                        })),
                                )),
                        ),
                )
                .into_any_element(),
        )
    }

    /// Keep the focused row in view after the keys moved it (the scroll moves only as far as
    /// needed).
    fn reveal_selected(&mut self, window: &mut Window) {
        if !std::mem::take(&mut self.reveal) {
            return;
        }
        let bounds = self.row_bounds.clone();
        let scroll = self.scroll.clone();
        window.on_next_frame(move |window, _| {
            let Some(row) = bounds.get() else { return };
            let view = scroll.bounds();
            let mut offset = scroll.offset();
            if row.top() < view.top() {
                offset.y += view.top() - row.top();
            } else if row.bottom() > view.bottom() {
                offset.y -= row.bottom() - view.bottom();
            } else {
                return;
            }
            scroll.set_offset(point(offset.x, offset.y));
            window.refresh();
        });
    }
}

impl Focusable for BillsPage {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// Bills & income as the person left it, for Back (`Page::save_view`).
struct BillsView {
    filter: String,
    item: Option<Item>,
}

impl Page for BillsPage {
    fn route(&self) -> Route {
        Route::BillsAndIncome
    }

    fn draws_header(&self) -> bool {
        true
    }

    fn save_view(&self, _: &Window, _: &App) -> Option<crate::pages::ViewState> {
        Some(crate::pages::ViewState::new(BillsView {
            filter: self.filter.key().to_string(),
            item: self.items.get(self.selected).cloned(),
        }))
    }

    fn restore_view(
        &mut self,
        view: crate::pages::ViewState,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(v) = view.take::<BillsView>() else {
            return;
        };
        self.choose_status(&v.filter, cx);
        self.restore_key = v.item.filter(|i| matches!(i, Item::Schedule { .. }));
        self.rebuild_items();
        cx.notify();
    }

    fn commands(&self) -> &'static [CommandId] {
        &[
            CommandId::AddItem,
            CommandId::ShowOccurrences,
            CommandId::EditItem,
            CommandId::PauseResume,
            CommandId::EndSchedule,
            CommandId::DetectNow,
        ]
    }

    fn add_label(&self) -> Option<&'static str> {
        Some("New scheduled transaction")
    }

    fn hints(&self) -> &'static [CommandId] {
        &[
            CommandId::SelectNext,
            CommandId::OpenItem,
            CommandId::ShowOccurrences,
            CommandId::EditItem,
        ]
    }

    fn anchor(&self, window: &Window, cx: &App) -> Option<Anchor> {
        if !self.focus.contains_focused(window, cx) {
            return None;
        }
        self.items
            .get(self.selected)
            .and_then(|i| self.item_anchor(i))
    }
}

impl Render for BillsPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        {
            use crate::pages::columns::{Sample, Text, fit};
            let (amount, due) = (COLUMNS[AMOUNT].0, COLUMNS[DUE].0);
            self.widths[AMOUNT] = f32::from(fit(Sample::Amount, Text::SMALL, amount, window, cx));
            self.widths[DUE] = f32::from(fit(Sample::Date, Text::SMALL, due, window, cx));
        }
        let t = tokens(cx);
        self.follow_edit_link(window, cx);
        if self.new_waiting && !self.accounts.is_empty() {
            self.new_waiting = false;
            self.open_sheet(None, window, cx);
        }
        // A live update took away the row whose menu is open: the menu goes with it.
        if self
            .menu
            .as_ref()
            .is_some_and(|m| !self.items.contains(&m.item))
        {
            self.close_menu(window, cx);
        }
        self.reveal_selected(window);
        let now = Instant::now();
        let reduced = crate::appearance::Appearance::global(cx).reduced_motion;
        let glowing =
            self.glows.prune(now) | self.panel.as_mut().is_some_and(|p| p.glows.prune(now));
        if glowing && !reduced {
            window.request_animation_frame();
        }
        let filter = self.filter;
        self.status_choice.sync(
            StatusFilter::ALL
                .iter()
                .map(|s| Opt::new(s.key(), s.label()))
                .collect(),
            filter.key(),
            window,
            cx,
        );
        let focused = self.focus.contains_focused(window, cx);
        let n = self.items.len();

        let mut cards: Vec<AnyElement> = Vec::new();
        match &self.load {
            Load::Waiting => cards
                .push(note("Sign in to see your scheduled transactions.", cx).into_any_element()),
            Load::Loading if self.groups.is_empty() => cards.push(status(
                "bills-loading",
                "Loading the scheduled transactions…",
                cx,
            )),
            Load::Failed(e) => cards.push(error(
                "bills-load-error",
                format!("The scheduled transactions did not load: {e}"),
                cx,
            )),
            _ => {}
        }
        if matches!(self.load, Load::Loaded(_)) && self.groups.is_empty() {
            cards.push(
                div()
                    .id("bills-empty")
                    .p_4()
                    .rounded_md()
                    .border_1()
                    .border_color(hsla(t.border))
                    .bg(hsla(t.raised))
                    .child(note(filter.empty_words(), cx))
                    .into_any_element(),
            );
        }
        let session = self.state.read(cx).session.clone();
        let mut ix = 0;
        let groups = self.groups.clone();
        for (gi, g) in groups.iter().enumerate() {
            let account = g.account.clone();
            let forecast_route = session.account(&account.id).map(|a| Route::Account {
                id: a.id.clone(),
                name: a.name.clone(),
            });
            let mut card = div()
                .id(("bills-card", gi))
                .role(Role::Region)
                .aria_label(account.name.clone())
                .flex()
                .flex_col()
                .gap_1()
                .p_3()
                .rounded_md()
                .border_1()
                .border_color(hsla(t.border))
                .bg(hsla(t.raised))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_baseline()
                        .gap_3()
                        .child(
                            ui::heading(format!("bills-card-title-{gi}"), 2, account.name.clone())
                                .text_lg()
                                .font_weight(gpui::FontWeight::SEMIBOLD),
                        )
                        .child(note(g.summary(), cx).flex_1())
                        .when_some(forecast_route, |d, route| {
                            d.child(tag(
                                format!("bills-forecast-{gi}"),
                                ui::button(format!("bills-forecast-{gi}"), "View forecast →")
                                    .link()
                                    .accessibility_label(format!(
                                        "View forecast for {}",
                                        account.name
                                    ))
                                    .on_press(move |w, cx| {
                                        report::event(
                                            cx,
                                            "bills_forecast",
                                            serde_json::json!({"account": route.title()}),
                                        );
                                        // With its 30-day forecast on and the chart shown (B4).
                                        if let Route::Account { id, name } = route.clone() {
                                            crate::pages::account::open_with_forecast(
                                                id, name, w, cx,
                                            );
                                        }
                                    }),
                            ))
                        }),
                )
                .child(self.table_header(cx));
            for r in &g.rows {
                card = card.child(self.render_row(ix, g, r, window, cx));
                ix += 1;
                let key = r.key(&g.account.id);
                if let Some(p) = &self.panel
                    && p.key == key
                {
                    ix += p.instances().len();
                }
            }
            cards.push(card.into_any_element());
        }

        let list = div()
            .id("bills-list")
            .role(Role::ListBox)
            .aria_label(format!("Scheduled transactions, {n} items"))
            .track_focus(&self.focus)
            .key_context(LIST)
            .on_action(
                cx.listener(|this, _: &SelectNext, _, cx| this.select(this.selected + 1, cx)),
            )
            .on_action(cx.listener(|this, _: &SelectPrev, _, cx| {
                this.select(this.selected.saturating_sub(1), cx)
            }))
            .on_action(
                cx.listener(|this, _: &SelectPageDown, _, cx| this.select(this.selected + 8, cx)),
            )
            .on_action(cx.listener(|this, _: &SelectPageUp, _, cx| {
                this.select(this.selected.saturating_sub(8), cx)
            }))
            .on_action(cx.listener(|this, _: &SelectFirst, _, cx| this.select(0, cx)))
            .on_action(cx.listener(|this, _: &SelectLast, _, cx| this.select(usize::MAX, cx)))
            .on_action(cx.listener(|this, _: &OpenItem, w, cx| this.open_selected(w, cx)))
            .flex()
            .flex_col()
            .gap_3()
            .p_1()
            .rounded_md()
            .border_2()
            .border_color(ui::focus_border(focused, cx))
            .children(cards);

        let content = div()
            .id("bills-scroll")
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .p_4()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(self.header(cx))
                    .children(self.notices(cx))
                    .child(list),
            );

        let confirm = self.render_confirm(cx);
        div()
            .id("page")
            .role(Role::Main)
            .aria_label("Bills & income")
            .size_full()
            .relative()
            .flex()
            .on_action(cx.listener(|this, _: &AddItem, w, cx| {
                if !this.blocked() {
                    this.new_schedule(w, cx)
                }
            }))
            .on_action(cx.listener(|this, _: &ShowOccurrences, w, cx| this.on_occurrences(w, cx)))
            .on_action(cx.listener(|this, _: &EditItem, w, cx| this.on_edit(w, cx)))
            .on_action(cx.listener(|this, _: &PauseResume, _, cx| {
                if !this.blocked() {
                    this.pause_resume(cx)
                }
            }))
            .on_action(cx.listener(|this, _: &EndSchedule, w, cx| this.on_end(w, cx)))
            .on_action(cx.listener(|this, _: &DetectNow, _, cx| {
                if !this.blocked() {
                    this.detect(cx)
                }
            }))
            // Measured as it is drawn; a width that changes the sheet's draws it again.
            .child(
                gpui::canvas(
                    {
                        let (room, sheet) = (self.room.clone(), self.sheet.clone());
                        move |b, _, cx| {
                            let was = room.replace(b.size.width);
                            if sheet::width_in(was) != sheet::width_in(b.size.width)
                                && let Some(sheet) = sheet
                            {
                                cx.defer(move |cx| sheet.update(cx, |_, cx| cx.notify()));
                            }
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .child(content)
            .children(self.sheet.clone())
            .children(confirm)
    }
}
