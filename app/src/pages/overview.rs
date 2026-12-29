//! The Overview (issue #9): the web app's Overview (server main, `pages/Dashboard.tsx` and
//! `pages/overview/`).
//!
//! - **Header** (`kit::page_header`, L80): Back and Forward, the title, the server's ledger day
//!   and the bank feed line (a link to Settings › Connections) as its facts, and Sync now as
//!   its main action ([`super::sync_now`], shared with the Accounts list).
//! - **Finish setting up** and **New bank accounts** (administrators, `overview::checklist`).
//! - **Net worth:** the chart kit's Net worth chart (its ranges, tiles and day cards), then the
//!   unvested-stock scenario from `GET /networth/potential`.
//! - **Needs attention:** the Needs attention page's model and cards in their preview form
//!   ([`AttentionPage::preview`]): the counted levels, a tab per type, its first items with every
//!   button, See all, Review N, Done for you.
//! - **Spending in {month}:** the chart kit's Spending chart for the month to the ledger day,
//!   the budget line (exactly one active budget) and Income / Spending / Left over.
//! - **Coming up:** the soonest expected rows of the next 30 days, then a forecast line for up
//!   to two checking accounts from each account's balance chart read (forecast alone): the
//!   app computes no figure.
//! - **Recent transactions:** the newest pending and posted rows. A row of Recent or Coming up
//!   opens its account's register with that row selected and in view (O2, L80).
//!
//! **Back** restores the page as it was left: its scroll and the rows chosen in its lists
//! ([`OverviewView`]). A list that reads again keeps its rows, dimmed, until the answer comes.
//!
//! **Keyboard** (L4): Tab moves between the parts (Sync now, each chart, the Needs attention
//! tabs and items, the two lists, their buttons); inside a part j/k (and the arrows, Home, End)
//! move and Enter opens; `a`/`c` ask about the focused item, `p` about the page. **Pointer:**
//! every row, button and chart day is clickable. **Live:** each list read is a `/live`
//! subscription; a changed row glows with its previous values struck through.

use crate::agent::api::ApiAnchor;
use crate::agent::store;
use crate::appearance::{hsla, tokens};
use crate::charts::read::{BalanceChart, BalanceQuery};
use crate::charts::{Chart, ChartEvent, ChartView, Request};
use crate::commands::{
    CommandId, Dismiss, LIST, OpenItem, SelectFirst, SelectLast, SelectNext, SelectPrev,
    SyncNow as SyncAct,
};
use crate::data::{Cleared, Row};
use crate::live::glow::{Glows, Merge, Previous};
use crate::live::{self, LiveEvent};
use crate::money::Amount;
use crate::nav::Route;
use crate::net::NetError;
use crate::overview::wire::{
    Budget, BudgetStatus, Named, Potential, Schedule, ScheduleDetail, Txn, TxnPage,
};
use crate::overview::words::{self, Names};
use crate::overview::{Read, Source};
use crate::pages::Page;
use crate::pages::attention::AttentionPage;
use crate::pages::split_card::SplitCards;
use crate::pages::sync_now::{self, SyncNow};
use crate::report;
use crate::shell;
use crate::shell::agent_panel::{self, Anchor};
use crate::shell::state::AppState;
use crate::ui;
use gpui::{
    AccessibleAction, App, Context, Entity, FocusHandle, Focusable, IntoElement, Render, Role,
    ScrollHandle, SharedString, Window, div, prelude::*, px,
};
use gpui_component::Selectable as _;
use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Instant;

/// A read's state.
#[derive(Clone, Debug, PartialEq)]
enum Load<T> {
    Idle,
    Loading,
    Failed(String),
    Ready(T),
}

impl<T> Load<T> {
    fn ready(&self) -> Option<&T> {
        match self {
            Load::Ready(t) => Some(t),
            _ => None,
        }
    }
}

/// One line of Coming up: an expected row, or a checking account's forecast line.
#[derive(Clone, Debug)]
enum Coming {
    Row(usize),
    Forecast(usize),
}

/// A checking account's forecast line, from its balance chart read.
struct Forecast {
    account: Named,
    chart: Load<Rc<BalanceChart>>,
}

/// The Overview as the person left it, for Back (`Page::save_view`).
#[derive(Clone, Debug, PartialEq)]
pub struct OverviewView {
    pub scroll: gpui::Point<gpui::Pixels>,
    pub coming: usize,
    pub recent: usize,
}

/// The Including unvested lines at the foot of the Net worth card (O3): the Overview draws them
/// through the chart's footer, so they sit inside its card.
pub struct UnvestedView {
    page: gpui::WeakEntity<OverviewPage>,
}

impl Render for UnvestedView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(page) = self.page.upgrade() else {
            return div().into_any_element();
        };
        page.read(cx)
            .unvested_el(self.page.clone(), cx)
            .unwrap_or_else(|| div().into_any_element())
    }
}

/// Which list has a row: Coming up or Recent transactions.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum List {
    Coming,
    Recent,
}

pub struct OverviewPage {
    state: Entity<AppState>,
    source: Option<Source>,
    /// The server's ledger day (the net worth read carries it).
    today: Option<String>,
    net_worth: Entity<ChartView>,
    spending: Option<Entity<ChartView>>,
    attention: Entity<AttentionPage>,
    sync: SyncNow,
    connections_error: Option<String>,
    /// The checklist and New bank accounts (administrators; `None` for others or before read).
    setup: Option<crate::overview::checklist::Setup>,
    /// The checklist was dismissed on this computer.
    checklist_dismissed: bool,
    setup_epoch: u64,
    /// The view a Back hands over, kept until the lists it names have their rows.
    pending_view: Option<OverviewView>,
    /// The lists reading again over rows already shown (drawn dimmed meanwhile).
    refreshing: std::collections::HashSet<List>,
    /// The Including unvested lines, drawn at the Net worth card's foot.
    unvested: Entity<UnvestedView>,
    potential: Load<Potential>,
    unvested_open: bool,
    budgets: Load<Vec<Budget>>,
    budget: Load<BudgetStatus>,
    schedules: Load<Vec<Schedule>>,
    accounts: Vec<Named>,
    all_accounts: Vec<Named>,
    categories: Vec<Named>,
    names: Names,
    expected: Load<Vec<Txn>>,
    recent: Load<Vec<Txn>>,
    forecasts: Vec<Forecast>,
    coming_focus: FocusHandle,
    recent_focus: FocusHandle,
    coming_sel: usize,
    recent_sel: usize,
    recent_bounds: ScrollHandle,
    /// Recent transactions' width as last drawn, for [`Self::recent_stacked`].
    recent_width: Rc<Cell<Option<gpui::Pixels>>>,
    live: HashMap<Read, live::Subscription>,
    glows: Glows,
    glow_timer: Option<gpui::Task<()>>,
    /// Bumped by sign-out; a late answer is dropped.
    generation: u64,
    /// The page's scroll, and the part that had the focus when it was last drawn: a part that
    /// takes the focus (Tab, a screen reader) is scrolled into view.
    scroll: ScrollHandle,
    focused_part: Option<usize>,
    /// The split card a recent split row shows on hover and keyboard focus (decision 210).
    split_cards: SplitCards,
    /// The schedule icons' tab stops (S8).
    schedule_focus: crate::pages::register_row::IconFocus,
    /// Coming up's planned rows by transaction id: (the row's date when read, its occurrence's
    /// date), from their schedules' occurrences.
    occurrences: HashMap<String, (String, Option<String>)>,
    /// The schedules being read for them.
    occurrence_reads: std::collections::HashSet<String>,
}

impl OverviewPage {
    pub fn new(state: Entity<AppState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let net_worth =
            cx.new(|cx| ChartView::new(Request::NetWorth { range: None }, state.clone(), cx));
        // Spending and Coming up count from the server's ledger day, which the net worth read
        // carries.
        cx.subscribe(&net_worth, |this, _, ev: &ChartEvent, cx| {
            if let ChartEvent::Loaded { today: Some(today) } = ev {
                this.ledger_day(today.as_str().to_string(), cx);
            }
        })
        .detach();
        let attention = cx.new(|cx| AttentionPage::preview(state.clone(), window, cx));
        cx.subscribe(&live::hub(cx), |this, _, ev: &LiveEvent, cx| {
            this.on_live(ev, cx)
        })
        .detach();
        cx.observe(&state, |this, _, cx| this.connect(cx)).detach();
        let me = cx.entity().downgrade();
        let unvested = cx.new(|_| UnvestedView { page: me });
        net_worth.update(cx, |c, cx| c.set_footer(Some(unvested.clone().into()), cx));
        let checklist_dismissed = state
            .read(cx)
            .config
            .config_dir
            .as_deref()
            .is_some_and(crate::overview::checklist::dismissed);
        let mut this = OverviewPage {
            state,
            source: None,
            today: None,
            net_worth,
            spending: None,
            attention,
            sync: SyncNow::default(),
            connections_error: None,
            setup: None,
            checklist_dismissed,
            setup_epoch: 0,
            pending_view: None,
            refreshing: Default::default(),
            unvested,
            potential: Load::Idle,
            unvested_open: false,
            budgets: Load::Idle,
            budget: Load::Idle,
            schedules: Load::Idle,
            accounts: Vec::new(),
            all_accounts: Vec::new(),
            categories: Vec::new(),
            names: Names::default(),
            expected: Load::Idle,
            recent: Load::Idle,
            forecasts: Vec::new(),
            coming_focus: cx.focus_handle().tab_stop(true),
            recent_focus: cx.focus_handle().tab_stop(true),
            coming_sel: 0,
            recent_sel: 0,
            recent_bounds: ScrollHandle::new(),
            recent_width: Rc::default(),
            live: HashMap::new(),
            glows: Glows::default(),
            glow_timer: None,
            generation: 0,
            scroll: ScrollHandle::new(),
            focused_part: None,
            split_cards: SplitCards::default(),
            schedule_focus: Default::default(),
            occurrences: HashMap::new(),
            occurrence_reads: Default::default(),
        };
        this.connect(cx);
        this
    }

    /// Start once there is somewhere to read from (signed in, or synthetic data); stop when
    /// signed out.
    fn connect(&mut self, cx: &mut Context<Self>) {
        let s = self.state.read(cx);
        let source = if let Some(api) = s.api.clone() {
            Some(Source::Server(api))
        } else if s.config.synthetic {
            Some(Source::Synthetic)
        } else {
            None
        };
        match (&self.source, source) {
            (None, Some(source)) => {
                self.source = Some(source);
                for r in [
                    Read::Connections,
                    Read::Potential,
                    Read::Budgets,
                    Read::Schedules,
                    Read::Accounts,
                    Read::AllAccounts,
                    Read::Categories,
                    Read::Recent,
                ] {
                    self.read(r, cx);
                }
                if let Some(today) = self.today.clone() {
                    self.read(Read::Expected { today, offset: 0 }, cx);
                }
            }
            (Some(_), None) => self.signed_out(cx),
            _ => {}
        }
    }

    fn signed_out(&mut self, cx: &mut Context<Self>) {
        self.generation += 1;
        self.source = None;
        self.setup_epoch += 1;
        self.setup = None;
        self.live.clear();
        self.sync.clear();
        self.glows.clear();
        self.potential = Load::Idle;
        self.unvested.update(cx, |_, cx| cx.notify());
        self.pending_view = None;
        self.refreshing.clear();
        self.budgets = Load::Idle;
        self.budget = Load::Idle;
        self.schedules = Load::Idle;
        self.expected = Load::Idle;
        self.recent = Load::Idle;
        self.forecasts.clear();
        self.occurrences.clear();
        self.occurrence_reads.clear();
        cx.notify();
    }

    /// The ledger day arrived (or changed): the Spending chart for its month, and Coming up.
    fn ledger_day(&mut self, today: String, cx: &mut Context<Self>) {
        if self.today.as_deref() == Some(today.as_str()) {
            return;
        }
        self.today = Some(today.clone());
        let Some(day) = crate::charts::read::Day::parse(&today) else {
            return;
        };
        // The web card's read: the month to the ledger day, the five largest categories.
        let request = Request::Spending {
            accounts: vec![],
            start: day.month_start(),
            end: day.clone(),
            limit: 5,
            previous: None,
        };
        let title: SharedString = format!("Spending in {}", words::month_name(&today)).into();
        match &self.spending {
            Some(chart) => chart.update(cx, |c, cx| {
                c.set_title(Some(title), cx);
                c.load(request, cx);
            }),
            None => {
                let state = self.state.clone();
                let chart = cx.new(|cx| {
                    let mut c = ChartView::new(request, state, cx);
                    c.set_title(Some(title), cx);
                    c.set_empty(Some("No spending yet this month.".into()), cx);
                    c
                });
                self.spending = Some(chart);
            }
        }
        self.sync_budget_line(cx);
        if self.source.is_some() {
            self.read(Read::Expected { today, offset: 0 }, cx);
        }
        cx.notify();
    }

    // ---- reading ----------------------------------------------------------------------------

    /// Read `r` now, and keep it current on the live socket (the head of a list; a second
    /// read at the end of the expected rows is REST only).
    fn read(&mut self, r: Read, cx: &mut Context<Self>) {
        let Some(source) = self.source.clone() else {
            return;
        };
        self.set_loading(&r);
        if matches!(source, Source::Server(_))
            && !matches!(r, Read::Expected { offset: 1.., .. } | Read::Schedule(_))
        {
            self.subscribe(r.clone(), cx);
        }
        let path = r.path();
        let generation = self.generation;
        if matches!(source, Source::Synthetic) {
            // Answered on the next turn, as a server's would be.
            cx.spawn(async move |this, cx| {
                let result = source.read(path).await.map_err(|e| e.to_string());
                this.update(cx, |this, cx| {
                    if this.generation == generation {
                        this.landed(&r, result, false, cx);
                    }
                })
                .ok();
            })
            .detach();
            return;
        }
        let rx = crate::net::spawn(async move { source.read(path).await });
        cx.spawn(async move |this, cx| {
            let result = rx
                .recv()
                .await
                .unwrap_or_else(|e| Err(NetError::Other(e.to_string())));
            this.update(cx, |this, cx| {
                if this.generation != generation {
                    return;
                }
                let result = result.map_err(|e| {
                    // A revoked grant or a changed identity is the app's to handle.
                    this.state.update(cx, |s, cx| s.request_failed(&e, cx));
                    // The person reads a sentence; the server's own text goes to the log.
                    let (sentence, raw) = crate::kit::notice::error_sentence(&e);
                    log::warn!("overview read {} failed: {raw}", r.path());
                    sentence
                });
                this.landed(&r, result, false, cx);
            })
            .ok();
        })
        .detach();
    }

    fn subscribe(&mut self, r: Read, cx: &mut Context<Self>) {
        // One expected subscription: the newest ledger day's.
        if let Read::Expected { .. } = r {
            self.live
                .retain(|k, _| !matches!(k, Read::Expected { .. }) || *k == r);
        }
        if let Read::BudgetStatus(_) = r {
            self.live
                .retain(|k, _| !matches!(k, Read::BudgetStatus(_)) || *k == r);
        }
        if self.live.contains_key(&r) {
            return;
        }
        let (path, query) = crate::reads::split(&r.path());
        let sub = live::subscribe(cx, r.live_name(), &path, query);
        self.live.insert(r, sub);
    }

    fn set_loading(&mut self, r: &Read) {
        fn loading<T>(l: &mut Load<T>) {
            if !matches!(l, Load::Ready(_)) {
                *l = Load::Loading;
            }
        }
        match r {
            Read::Potential => loading(&mut self.potential),
            Read::Budgets => loading(&mut self.budgets),
            Read::BudgetStatus(_) => loading(&mut self.budget),
            Read::Schedules => loading(&mut self.schedules),
            Read::Expected { offset: 0, .. } => {
                if matches!(self.expected, Load::Ready(_)) {
                    self.refreshing.insert(List::Coming);
                }
                loading(&mut self.expected)
            }
            Read::Recent => {
                if matches!(self.recent, Load::Ready(_)) {
                    self.refreshing.insert(List::Recent);
                }
                loading(&mut self.recent)
            }
            _ => {}
        }
    }

    fn on_live(&mut self, ev: &LiveEvent, cx: &mut Context<Self>) {
        match ev {
            LiveEvent::Answer {
                id,
                status,
                body,
                first,
            } => {
                let Some(r) = self
                    .live
                    .iter()
                    .find(|(_, s)| s.id() == id)
                    .map(|(k, _)| k.clone())
                else {
                    return;
                };
                let result = if *status == 200 {
                    Ok((**body).clone())
                } else {
                    Err(crate::attention::wire::error_detail(body))
                };
                self.landed(&r, result, !*first, cx);
            }
            LiveEvent::Changed(c) if !self.live.is_empty() => {
                self.glows.notice(c, Instant::now());
            }
            _ => {}
        }
    }

    /// An answer to a read. `change`: a live update after the first answer (rows may glow).
    fn landed(
        &mut self,
        r: &Read,
        result: Result<serde_json::Value, String>,
        change: bool,
        cx: &mut Context<Self>,
    ) {
        fn parse<T: serde::de::DeserializeOwned>(
            r: Result<serde_json::Value, String>,
        ) -> Result<T, String> {
            let v = r?;
            serde_json::from_value(v).map_err(|e| format!("the answer did not read: {e}"))
        }
        // A failed live answer keeps what was shown; only a first read shows its error.
        fn set<T>(l: &mut Load<T>, r: Result<T, String>) {
            match r {
                Ok(v) => *l = Load::Ready(v),
                Err(_) if matches!(l, Load::Ready(_)) => {}
                Err(e) => *l = Load::Failed(e),
            }
        }
        report::event(
            cx,
            "overview_read",
            serde_json::json!({"read": r.live_name(), "path": r.path(), "ok": result.is_ok(), "live": change,
                               "error": result.as_ref().err()}),
        );
        match r {
            Read::Connections => match parse::<Vec<crate::accounts::ApiConnection>>(result) {
                Ok(c) => {
                    self.sync.set_connections(c);
                    if let Some(api) = self.state.read(cx).api.clone() {
                        self.setup_epoch += 1;
                        let epoch = self.setup_epoch;
                        let rx = crate::net::spawn(async move {
                            crate::overview::checklist::load(&api).await
                        });
                        cx.spawn(async move |weak, cx| {
                            let status = rx.recv().await.ok().flatten();
                            weak.update(cx, |p, cx| {
                                if p.setup_epoch == epoch {
                                    p.setup = status;
                                    cx.notify();
                                }
                            })
                            .ok();
                        })
                        .detach();
                    }
                    self.connections_error = None;
                }
                Err(e) if self.sync.connections().is_empty() => self.connections_error = Some(e),
                Err(_) => {}
            },
            Read::Potential => {
                set(&mut self.potential, parse(result));
                self.unvested.update(cx, |_, cx| cx.notify());
            }
            Read::Budgets => {
                set(&mut self.budgets, parse(result));
                // With several active budgets no one of them is "the" budget.
                let active: Vec<String> = self
                    .budgets
                    .ready()
                    .into_iter()
                    .flatten()
                    .filter(|b| b.is_active)
                    .map(|b| b.id.clone())
                    .collect();
                match active.as_slice() {
                    [id] => self.read(Read::BudgetStatus(id.clone()), cx),
                    _ => {
                        self.budget = Load::Idle;
                        self.live.retain(|k, _| !matches!(k, Read::BudgetStatus(_)));
                    }
                }
                self.sync_budget_line(cx);
            }
            Read::BudgetStatus(_) => {
                set(&mut self.budget, parse(result));
                self.sync_budget_line(cx);
            }
            Read::Schedules => set(&mut self.schedules, parse(result)),
            Read::Accounts => {
                if let Ok(a) = parse::<Vec<Named>>(result) {
                    let checking: Vec<Named> = a
                        .iter()
                        .filter(|a| a.account_type == "checking")
                        .take(words::CHECKING_SHOWN)
                        .cloned()
                        .collect();
                    let ids = |v: &[Named]| v.iter().map(|a| a.id.clone()).collect::<Vec<_>>();
                    let same = ids(&checking)
                        == self
                            .forecasts
                            .iter()
                            .map(|f| f.account.id.clone())
                            .collect::<Vec<_>>();
                    self.accounts = a;
                    if !same {
                        self.forecasts = checking
                            .into_iter()
                            .map(|account| Forecast {
                                account,
                                chart: Load::Idle,
                            })
                            .collect();
                        self.read_forecasts(cx);
                    }
                }
            }
            Read::AllAccounts => {
                if let Ok(a) = parse::<Vec<Named>>(result) {
                    self.all_accounts = a;
                    self.rebuild_names();
                }
            }
            Read::Categories => {
                if let Ok(c) = parse::<Vec<Named>>(result) {
                    self.categories = c;
                    self.rebuild_names();
                }
            }
            Read::Expected { today, offset } => {
                if Some(today) != self.today.as_ref() {
                    return;
                }
                match parse::<TxnPage>(result) {
                    // The list is newest first, so the soonest rows are its last: read its end
                    // when they do not all fit.
                    Ok(page) if *offset == 0 && page.total > words::SHOWN => {
                        self.read(
                            Read::Expected {
                                today: today.clone(),
                                offset: page.total - words::SHOWN,
                            },
                            cx,
                        );
                    }
                    Ok(page) => {
                        self.refreshing.remove(&List::Coming);
                        let mut rows = page.items;
                        rows.reverse();
                        self.set_rows(List::Coming, rows, change, cx);
                        self.apply_pending_view();
                        self.read_occurrences(cx);
                        // A changed plan moves the forecast too.
                        if change {
                            self.read_forecasts(cx);
                        }
                    }
                    Err(e) => {
                        self.refreshing.remove(&List::Coming);
                        set(&mut self.expected, Err(e))
                    }
                }
            }
            Read::Recent => {
                self.refreshing.remove(&List::Recent);
                match parse::<TxnPage>(result) {
                    Ok(page) => self.set_rows(List::Recent, page.items, change, cx),
                    Err(e) => set(&mut self.recent, Err(e)),
                }
                self.apply_pending_view();
            }
            Read::Schedule(id) => {
                self.occurrence_reads.remove(id);
                // A failed read leaves the row asked about without its date.
                if let Ok(d) = parse::<ScheduleDetail>(result) {
                    for o in d.instances {
                        self.occurrences
                            .insert(o.transaction_id, (o.date, o.occurrence_date));
                    }
                }
            }
        }
        cx.notify();
    }

    /// Which occurrence each of Coming up's planned rows is: its schedule's occurrences, read
    /// once per schedule and again when a row's date moved (the web reads them when asked; the
    /// app's anchor is ready when the row is focused).
    fn read_occurrences(&mut self, cx: &mut Context<Self>) {
        let wanted: Vec<String> = self
            .rows(List::Coming)
            .iter()
            .filter(|t| {
                self.occurrences
                    .get(&t.id)
                    .is_none_or(|(date, _)| *date != t.date)
            })
            .filter_map(|t| t.schedule_id.clone())
            .filter(|s| !self.occurrence_reads.contains(s))
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect();
        for id in wanted {
            self.occurrence_reads.insert(id.clone());
            self.read(Read::Schedule(id), cx);
        }
    }

    fn rebuild_names(&mut self) {
        self.names = Names::new([&self.categories[..], &self.all_accounts[..]]);
    }

    /// Each checking account's balance chart read with the forecast alone (`history=off`,
    /// `forecast=30`): its lowest point and the lines it crosses are the account page's.
    fn read_forecasts(&mut self, cx: &mut Context<Self>) {
        let Some(source) = self.source.clone() else {
            return;
        };
        let generation = self.generation;
        for (ix, f) in self.forecasts.iter_mut().enumerate() {
            if !matches!(f.chart, Load::Ready(_)) {
                f.chart = Load::Loading;
            }
            let request = Request::Balance {
                account_id: f.account.id.clone(),
                query: BalanceQuery {
                    history: None,
                    forecast: Some(words::COMING_UP_DAYS as u32),
                },
            };
            let id = f.account.id.clone();
            let land = move |this: &mut Self, r: Result<Chart, String>, cx: &mut Context<Self>| {
                let Some(f) = this.forecasts.get_mut(ix).filter(|f| f.account.id == id) else {
                    return;
                };
                match r {
                    Ok(Chart::Balance(b)) => f.chart = Load::Ready(Rc::new(b)),
                    Ok(_) => f.chart = Load::Failed("not a balance chart".into()),
                    Err(_) if matches!(f.chart, Load::Ready(_)) => {}
                    Err(e) => f.chart = Load::Failed(e),
                }
                report::event(
                    cx,
                    "overview_forecast",
                    serde_json::json!({"account": f.account.name,
                        "line": this.forecast_words(ix).map(|w| w.0)}),
                );
                cx.notify();
            };
            match &source {
                Source::Synthetic => {
                    let chart = request.synthetic();
                    cx.spawn(async move |this, cx| {
                        this.update(cx, |this, cx| {
                            if this.generation == generation {
                                land(this, Ok(chart), cx)
                            }
                        })
                        .ok();
                    })
                    .detach();
                }
                Source::Server(api) => {
                    let api = api.clone();
                    let rx = crate::net::spawn(async move {
                        crate::charts::source::fetch(&api, &request).await
                    });
                    cx.spawn(async move |this, cx| {
                        let r = rx
                            .recv()
                            .await
                            .unwrap_or_else(|e| Err(NetError::Other(e.to_string())));
                        this.update(cx, |this, cx| {
                            if this.generation != generation {
                                return;
                            }
                            let r = r.map_err(|e| {
                                this.state.update(cx, |s, cx| s.request_failed(&e, cx));
                                e.to_string()
                            });
                            land(this, r, cx)
                        })
                        .ok();
                    })
                    .detach();
                }
            }
        }
    }

    /// The budget line under the Spending chart's tiles.
    fn sync_budget_line(&mut self, cx: &mut Context<Self>) {
        let line = match &self.budget {
            Load::Ready(s) => {
                words::budget_line(&s.totals.expense).map(|(w, over)| (SharedString::from(w), over))
            }
            Load::Failed(e) => Some((format!("Could not load the budget: {e}").into(), true)),
            _ => None,
        };
        let line = match (&self.budgets, line) {
            (Load::Failed(e), None) => Some((format!("Could not load budgets: {e}").into(), true)),
            (_, l) => l,
        };
        if let Some(chart) = &self.spending {
            chart.update(cx, |c, cx| c.set_line(line, cx));
        }
    }

    // ---- rows and glow ----------------------------------------------------------------------

    fn rows(&self, list: List) -> &[Txn] {
        match list {
            List::Coming => self.expected.ready().map(Vec::as_slice).unwrap_or(&[]),
            List::Recent => self.recent.ready().map(Vec::as_slice).unwrap_or(&[]),
        }
    }

    /// A row as the glow compares it: its date, its name, its amount and whether it posted.
    fn glow_row(&self, t: &Txn) -> Option<Row> {
        let view = words::across_accounts(t, &self.names);
        Some(Row {
            id: t.id.clone(),
            date: t.date.clone(),
            payee: self.row_name(t),
            amount: view
                .amount
                .unwrap_or_else(|| Amount::parse("0").expect("zero")),
            cleared: Cleared::from_status(&t.status),
        })
    }

    fn set_rows(&mut self, list: List, rows: Vec<Txn>, change: bool, cx: &mut Context<Self>) {
        let old: Vec<Row> = self
            .rows(list)
            .iter()
            .filter_map(|t| self.glow_row(t))
            .collect();
        let new: Vec<Row> = rows.iter().filter_map(|t| self.glow_row(t)).collect();
        let keep = self
            .rows(list)
            .get(match list {
                List::Coming => self.coming_sel,
                List::Recent => self.recent_sel,
            })
            .map(|t| t.id.clone());
        match list {
            List::Coming => self.expected = Load::Ready(rows),
            List::Recent => self.recent = Load::Ready(rows),
        }
        if let Some(id) = keep
            && let Some(ix) = self.rows(list).iter().position(|t| t.id == id)
        {
            match list {
                List::Coming => self.coming_sel = ix,
                List::Recent => self.recent_sel = ix,
            }
        }
        if !change {
            return;
        }
        let by_id: HashMap<&str, &Row> = old.iter().map(|r| (r.id.as_str(), r)).collect();
        let mut m = Merge {
            rows: new.clone(),
            head_len: new.len(),
            ..Merge::default()
        };
        for r in &new {
            match by_id.get(r.id.as_str()) {
                None => m.added.push(r.id.clone()),
                Some(o) => {
                    if let Some(p) = Previous::between(o, r) {
                        m.changed.push((r.id.clone(), p));
                    }
                }
            }
        }
        let ids: Vec<String> = new.iter().map(|r| r.id.clone()).collect();
        let lit = self
            .glows
            .merged(&m, &|id| ids.iter().any(|i| i == id), Instant::now());
        if !lit.is_empty() {
            report::event(
                cx,
                "overview_glow",
                serde_json::json!({"list": format!("{list:?}"), "lit": lit}),
            );
            self.glow_started(cx);
        }
    }

    /// Redraw while a glow lasts, and once it ends.
    fn glow_started(&mut self, cx: &mut Context<Self>) {
        self.glow_timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(live::glow::GLOW + std::time::Duration::from_millis(50))
                .await;
            this.update(cx, |this, cx| {
                this.glows.prune(Instant::now());
                cx.notify();
            })
            .ok();
        }));
    }

    // ---- what a row says --------------------------------------------------------------------

    /// What names a row: "Transfer to <account>", else its payee, else its description.
    fn row_name(&self, t: &Txn) -> String {
        let view = words::across_accounts(t, &self.names);
        // A split keeps its payee, as in the register.
        let transfer = if t.split_lines > 0 && !t.split_brief.is_empty() {
            None
        } else {
            view.transfer
        };
        transfer.unwrap_or_else(|| {
            t.payee
                .clone()
                .filter(|p| !p.is_empty())
                .or_else(|| t.description.clone().filter(|d| !d.is_empty()))
                .unwrap_or_else(|| "—".into())
        })
    }

    fn estimate(&self, t: &Txn) -> bool {
        t.schedule_id.as_ref().is_some_and(|id| {
            self.schedules.ready().is_some_and(|s| {
                s.iter()
                    .any(|s| &s.id == id && s.amount_type == "estimated")
            })
        })
    }

    fn account_name(&self, t: &Txn) -> Option<String> {
        t.account_path.as_deref().map(|p| self.names.name(p))
    }

    /// The account page a row opens (its register), when the account is known.
    fn account_route(&self, t: &Txn) -> Option<Route> {
        let path = t.account_path.as_deref()?;
        let id = self.names.account_id(path)?;
        Some(Route::Account {
            id: id.to_string(),
            name: self.names.name(path),
        })
    }

    /// Recent transactions' category cell: (text, a split's card for its hover and keyboard
    /// focus).
    fn category(&self, t: &Txn) -> Option<(String, Option<crate::splits::Card>)> {
        let view = words::across_accounts(t, &self.names);
        let named_by_transfer = t.split_lines == 0 || t.split_brief.is_empty();
        if let Some(transfer) = view.transfer {
            return Some((
                if named_by_transfer {
                    "Transfer".into()
                } else {
                    transfer
                },
                None,
            ));
        }
        if t.split_lines > 0 {
            let (label, _) = words::split_summary(t, &self.names);
            return Some((label, words::split_card(t, &self.names)));
        }
        t.category_path
            .as_deref()
            .map(|c| (self.names.name(c), None))
    }

    fn forecast_words(&self, ix: usize) -> Option<(String, bool)> {
        let f = self.forecasts.get(ix)?;
        match &f.chart {
            Load::Ready(b) => {
                let currency = if f.account.currency.is_empty() {
                    &b.currency
                } else {
                    &f.account.currency
                };
                words::forecast_line(&f.account.name, currency, b)
            }
            Load::Failed(e) => Some((
                format!("Could not load the {} forecast: {e}", f.account.name),
                true,
            )),
            _ => None,
        }
    }

    fn coming_items(&self) -> Vec<Coming> {
        let mut v: Vec<Coming> = (0..self.rows(List::Coming).len())
            .map(Coming::Row)
            .collect();
        v.extend(
            (0..self.forecasts.len())
                .filter(|&i| self.forecast_words(i).is_some())
                .map(Coming::Forecast),
        );
        v
    }

    fn coming_label(&self, item: &Coming) -> String {
        match item {
            Coming::Row(i) => {
                let Some(t) = self.rows(List::Coming).get(*i) else {
                    return String::new();
                };
                let view = words::across_accounts(t, &self.names);
                let mut parts = vec![
                    crate::data::date_words(&t.date, false).unwrap_or_else(|| t.date.clone()),
                    self.row_name(t),
                ];
                parts.extend(self.account_name(t));
                parts.push(words::amount_spoken(view.amount.as_ref(), self.estimate(t)));
                parts.join(", ")
            }
            Coming::Forecast(i) => self.forecast_words(*i).map(|w| w.0).unwrap_or_default(),
        }
    }

    /// A recent row's schedule icon (purser#1485), as the register draws it.
    fn schedule_mark(t: &Txn) -> Option<crate::register::rows::ScheduleMark> {
        t.schedule.as_ref().map(|s| {
            crate::register::rows::schedule_mark(
                s,
                t.schedule_id.as_deref(),
                &t.status,
                t.schedule_pinned,
            )
        })
    }

    fn recent_label(&self, t: &Txn) -> String {
        let view = words::across_accounts(t, &self.names);
        let mut parts = vec![
            crate::data::date_words(&t.date, false).unwrap_or_else(|| t.date.clone()),
            self.row_name(t),
        ];
        if let Some(m) = Self::schedule_mark(t) {
            parts.push(m.spoken());
        }
        match self.category(t) {
            // The card in words: the row's name carries what its card shows (decision 210).
            Some((text, Some(card))) => parts.push(format!("{text}. {}", card.spoken(""))),
            Some((text, None)) => parts.push(text),
            None => {}
        }
        if t.needs_review {
            parts.push("Needs review".into());
        }
        parts.extend(self.account_name(t));
        parts.push(words::amount_spoken(view.amount.as_ref(), false));
        if t.status == "pending" {
            parts.push("pending".into());
        }
        parts.join(", ")
    }

    /// A glowing row's accessible name adds what changed (DESIGN.md §4).
    fn with_glow(&self, mut label: String, id: &str, agent: &str, now: Instant) -> String {
        if let Some((g, _)) = self.glows.get(id, now) {
            label.push_str(", just changed");
            if g.by_agent {
                label.push_str(&format!(" by {agent}"));
            }
            if !g.previous.is_empty() {
                label.push_str(", ");
                label.push_str(&g.previous.spoken());
            }
        }
        label
    }

    // ---- anchors ----------------------------------------------------------------------------

    fn transaction_anchor(&self, t: &Txn) -> Anchor {
        let view = words::across_accounts(t, &self.names);
        let name = self.row_name(t);
        let label = format!(
            "Transaction · {name} · {} · {}",
            view.amount
                .as_ref()
                .map_or_else(|| "—".into(), |a| a.display().replacen('-', "−", 1)),
            words::format_date(&t.date)
        );
        Anchor {
            label: label.clone(),
            api: ApiAnchor::Transaction {
                transaction_id: t.id.clone(),
                account_id: t
                    .account_path
                    .as_deref()
                    .and_then(|p| self.names.account_id(p))
                    .map(String::from),
                label: Some(label),
                filters: None,
            },
        }
    }

    fn coming_anchor(&self, item: &Coming) -> Option<Anchor> {
        match item {
            Coming::Row(i) => {
                let t = self.rows(List::Coming).get(*i)?;
                Some(match &t.schedule_id {
                    // A planned row is its schedule's occurrence (the web's schedule_item).
                    Some(schedule) => {
                        let label = format!(
                            "Scheduled item · {} · {}",
                            self.row_name(t),
                            words::format_date(&t.date)
                        );
                        Anchor {
                            label: label.clone(),
                            api: ApiAnchor::ScheduleItem {
                                schedule_id: schedule.clone(),
                                // The occurrence the row is, so the agent knows which is meant.
                                occurrence_date: self
                                    .occurrences
                                    .get(&t.id)
                                    .filter(|(date, _)| *date == t.date)
                                    .and_then(|(_, slot)| slot.clone()),
                                label: Some(label),
                            },
                        }
                    }
                    None => self.transaction_anchor(t),
                })
            }
            Coming::Forecast(i) => {
                let f = self.forecasts.get(*i)?;
                let (words, _) = self.forecast_words(*i)?;
                Some(Anchor::account(&f.account.id, format!("Account · {words}")))
            }
        }
    }

    /// The recent split row whose card the keyboard shows: the focused row, while Recent
    /// transactions has the focus.
    fn keyboard_split(&self, window: &Window, cx: &App) -> Option<String> {
        if !self.recent_focus.contains_focused(window, cx) {
            return None;
        }
        self.rows(List::Recent)
            .get(self.recent_sel)
            .filter(|t| t.split_lines > 0 && !t.split_brief.is_empty())
            .map(|t| t.id.clone())
    }

    // ---- moving and opening -----------------------------------------------------------------

    fn len(&self, list: List) -> usize {
        match list {
            List::Coming => self.coming_items().len(),
            List::Recent => self.rows(List::Recent).len(),
        }
    }

    fn select(&mut self, list: List, ix: usize, cx: &mut Context<Self>) {
        let n = self.len(list);
        if n == 0 {
            return;
        }
        let ix = ix.min(n - 1);
        match list {
            List::Coming => self.coming_sel = ix,
            List::Recent => {
                self.recent_sel = ix;
                self.reveal_recent();
            }
        }
        cx.notify();
    }

    // The page owns the scroll. Measure the variable-height rows inside the list
    // (child zero is its header) so a wrapped memo never throws off End or Home.
    fn reveal_recent(&self) {
        let Some(row) = self.recent_bounds.bounds_for_item(self.recent_sel + 1) else {
            return;
        };
        let view = self.scroll.bounds();
        let delta = if row.top() < view.top() {
            view.top() - row.top()
        } else if row.bottom() > view.bottom() {
            view.bottom() - row.bottom()
        } else {
            return;
        };
        let mut offset = self.scroll.offset();
        offset.y += delta;
        self.scroll.set_offset(offset);
    }

    fn step(&mut self, list: List, delta: isize, cx: &mut Context<Self>) {
        let at = match list {
            List::Coming => self.coming_sel,
            List::Recent => self.recent_sel,
        } as isize;
        self.select(list, (at + delta).max(0) as usize, cx);
    }

    fn open(&mut self, list: List, window: &mut Window, cx: &mut Context<Self>) {
        let (anchor, route, item) = match list {
            List::Coming => {
                let items = self.coming_items();
                let Some(item) = items.get(self.coming_sel).cloned() else {
                    return;
                };
                let route = match &item {
                    Coming::Row(i) => self
                        .rows(List::Coming)
                        .get(*i)
                        .and_then(|t| self.account_route(t)),
                    Coming::Forecast(i) => self.forecasts.get(*i).map(|f| Route::Account {
                        id: f.account.id.clone(),
                        name: f.account.name.clone(),
                    }),
                };
                (self.coming_anchor(&item), route, self.coming_label(&item))
            }
            List::Recent => {
                let Some(t) = self.rows(List::Recent).get(self.recent_sel) else {
                    return;
                };
                (
                    Some(self.transaction_anchor(t)),
                    self.account_route(t),
                    self.row_name(t),
                )
            }
        };
        if let Some(kind) = agent_panel::take_pick(cx) {
            agent_panel::ask(kind, anchor.into_iter().collect(), window, cx);
            return;
        }
        // A row opens its account's register at that row, selected and in view (O2); a forecast
        // line opens the account at the 30 days it speaks of, as the web's `?forecast=30`.
        let row_id = match list {
            List::Coming => match self.coming_items().get(self.coming_sel) {
                Some(Coming::Row(i)) => self.rows(List::Coming).get(*i).map(|t| t.id.clone()),
                _ => None,
            },
            List::Recent => self
                .rows(List::Recent)
                .get(self.recent_sel)
                .map(|t| t.id.clone()),
        };
        report::event(
            cx,
            "item_opened",
            serde_json::json!({"page": "overview", "list": format!("{list:?}"), "item": item,
                               "route": route.as_ref().map(Route::kind), "transaction": row_id}),
        );
        match (route, row_id) {
            (Some(route), Some(id)) => shell::open_transaction(route, &id, window, cx),
            (Some(Route::Account { id, name }), None) => {
                crate::pages::account::open_with_forecast(id, name, window, cx)
            }
            _ => {}
        }
    }

    /// Put the saved view back once the lists it names have their rows.
    fn apply_pending_view(&mut self) {
        let Some(v) = self.pending_view.clone() else {
            return;
        };
        let ready = |l: &Load<Vec<Txn>>| !matches!(l, Load::Idle | Load::Loading);
        if !(ready(&self.recent) && (ready(&self.expected) || self.today.is_none())) {
            return;
        }
        self.pending_view = None;
        self.coming_sel = v.coming.min(self.coming_items().len().saturating_sub(1));
        self.recent_sel = v.recent.min(self.len(List::Recent).saturating_sub(1));
        self.scroll.set_offset(v.scroll);
    }

    /// Dismiss the checklist, remembered on this computer.
    fn dismiss_checklist(&mut self, cx: &mut Context<Self>) {
        self.checklist_dismissed = true;
        if let Some(dir) = self.state.read(cx).config.config_dir.clone()
            && let Err(e) = crate::overview::checklist::dismiss(&dir)
        {
            log::warn!("could not remember the dismissed checklist: {e}");
        }
        cx.notify();
    }

    fn sync_now(&mut self, cx: &mut Context<Self>) {
        let pending = self.sync.start(&self.state, cx);
        cx.notify();
        let Some(pending) = pending else { return };
        cx.spawn(async move |this, cx| {
            let result = pending.answer().await;
            this.update(cx, |this, cx| {
                let state = this.state.clone();
                this.sync.finish(result, &state, cx);
                // The pages read again after a sync that brought something new (decision 237);
                // the live socket brings the rest.
                for r in [Read::Connections, Read::Recent, Read::Accounts] {
                    this.read(r, cx);
                }
                if let Some(today) = this.today.clone() {
                    this.read(Read::Expected { today, offset: 0 }, cx);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Whether Coming up's list has the focus.
    pub fn coming_focused(&self, window: &Window, cx: &App) -> bool {
        self.coming_focus.contains_focused(window, cx)
    }

    /// Whether Recent transactions' list has the focus.
    pub fn recent_focused(&self, window: &Window, cx: &App) -> bool {
        self.recent_focus.contains_focused(window, cx)
    }

    /// The Net worth chart, for the in-process tests.
    pub fn net_worth(&self) -> &Entity<ChartView> {
        &self.net_worth
    }

    /// The Spending chart, once the ledger day is known.
    pub fn spending(&self) -> Option<&Entity<ChartView>> {
        self.spending.as_ref()
    }

    /// The Needs attention card.
    pub fn attention(&self) -> &Entity<AttentionPage> {
        &self.attention
    }

    /// What the lists say, for the in-process tests: Coming up's lines, then Recent's rows.
    pub fn list_labels(&self) -> (Vec<String>, Vec<String>) {
        (
            self.coming_items()
                .iter()
                .map(|i| self.coming_label(i))
                .collect(),
            self.rows(List::Recent)
                .iter()
                .map(|t| self.recent_label(t))
                .collect(),
        )
    }

    /// The rows chosen in Coming up and Recent transactions (tests).
    pub fn chosen(&self) -> (usize, usize) {
        (self.coming_sel, self.recent_sel)
    }

    /// Choose a row of Recent transactions, as j/k would (tests).
    pub fn choose_recent(&mut self, ix: usize, cx: &mut Context<Self>) {
        self.select(List::Recent, ix, cx);
    }

    /// The ids of Recent transactions' rows (tests).
    pub fn recent_ids(&self) -> Vec<String> {
        self.rows(List::Recent)
            .iter()
            .map(|t| t.id.clone())
            .collect()
    }

    /// Show the setup cards for `setup`, as an administrator's reads would (tests: the synthetic
    /// data has no administrator's reads).
    pub fn show_setup(&mut self, setup: crate::overview::checklist::Setup, cx: &mut Context<Self>) {
        self.setup = Some(setup);
        cx.notify();
    }

    /// The bank feed line, for the in-process tests.
    pub fn feed_words(&self) -> Option<String> {
        words::feed_line(
            &self
                .sync
                .connections()
                .iter()
                .map(|c| c.last_fetch_at.clone())
                .collect::<Vec<_>>(),
            sync_now::unix_now(),
        )
        .map(|l| l.0)
    }
}

impl Focusable for OverviewPage {
    /// The page opens on its first part, the Net worth chart.
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.net_worth.focus_handle(cx)
    }
}

impl Page for OverviewPage {
    fn route(&self) -> Route {
        Route::Overview
    }

    fn parts(&self) -> Vec<gpui::EntityId> {
        vec![self.attention.entity_id()]
    }

    fn draws_header(&self) -> bool {
        true
    }

    fn save_view(&self, _window: &Window, _cx: &App) -> Option<crate::pages::ViewState> {
        Some(crate::pages::ViewState::new(OverviewView {
            scroll: self.scroll.offset(),
            coming: self.coming_sel,
            recent: self.recent_sel,
        }))
    }

    fn restore_view(
        &mut self,
        view: crate::pages::ViewState,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(v) = view.take::<OverviewView>() {
            self.pending_view = Some(v);
            self.apply_pending_view();
            cx.notify();
        }
    }

    /// Sync now from the palette or another region (S6): the page's own button's action.
    fn run_command(&mut self, id: CommandId, _window: &mut Window, cx: &mut Context<Self>) -> bool {
        if id == CommandId::SyncNow && self.sync.offers() {
            self.sync_now(cx);
            return true;
        }
        false
    }

    fn commands(&self) -> &'static [CommandId] {
        if self.sync.offers() {
            &[CommandId::SyncNow]
        } else {
            &[]
        }
    }

    fn hints(&self) -> &'static [CommandId] {
        &[
            CommandId::SelectNext,
            CommandId::OpenItem,
            CommandId::ItemAction,
        ]
    }

    fn anchor(&self, window: &Window, cx: &App) -> Option<Anchor> {
        if let Some(a) = self.net_worth.read(cx).anchor(window, cx) {
            return Some(a);
        }
        if let Some(a) = self
            .spending
            .as_ref()
            .and_then(|c| c.read(cx).anchor(window, cx))
        {
            return Some(a);
        }
        if let Some(a) = self.attention.read(cx).anchor(window, cx) {
            return Some(a);
        }
        if self.coming_focus.contains_focused(window, cx) {
            return self
                .coming_items()
                .get(self.coming_sel)
                .and_then(|i| self.coming_anchor(i));
        }
        if self.recent_focus.contains_focused(window, cx) {
            return self
                .rows(List::Recent)
                .get(self.recent_sel)
                .map(|t| self.transaction_anchor(t));
        }
        None
    }

    fn reveal(
        &mut self,
        kind: &str,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if kind != "transaction" {
            return false;
        }
        if let Some(ix) = self.rows(List::Recent).iter().position(|t| t.id == id) {
            self.recent_sel = ix;
            window.focus(&self.recent_focus, cx);
            cx.notify();
            return true;
        }
        if let Some(ix) = self.rows(List::Coming).iter().position(|t| t.id == id) {
            self.coming_sel = ix;
            window.focus(&self.coming_focus, cx);
            cx.notify();
            return true;
        }
        false
    }

    fn entities_changed(
        &mut self,
        entities: &[(String, String)],
        agent: Option<&str>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let shown = |id: &str| {
            self.rows(List::Recent)
                .iter()
                .chain(self.rows(List::Coming))
                .any(|t| t.id == id)
        };
        let named: Vec<String> = entities
            .iter()
            .filter(|(k, id)| k == "transaction" && shown(id))
            .map(|(_, id)| id.clone())
            .collect();
        if named.is_empty() {
            return;
        }
        if agent.is_some() {
            let now = Instant::now();
            for id in &named {
                self.glows.agent_changed(id, Previous::default(), now);
            }
            self.glow_started(cx);
        }
        // Read the lists again: the new values come in and glow with what they were.
        self.read(Read::Recent, cx);
        if let Some(today) = self.today.clone() {
            self.read(Read::Expected { today, offset: 0 }, cx);
        }
    }
}

// ---- drawing --------------------------------------------------------------------------------------

/// A checklist step's link, by the step's id (a test selector, so a fixed name).
fn step_link(id: &str) -> &'static str {
    match id {
        "key" => "overview-step-key-go",
        "feed" => "overview-step-feed-go",
        "map" => "overview-step-map-go",
        _ => "overview-step-agent-go",
    }
}

/// The date and amount columns' least widths (#9); each list measures them from the UI font
/// (`date_amount_widths`, L52).
const DATE_W: f32 = 64.0;
const AMOUNT_W: f32 = 130.0;
/// The Recent list's word columns (O4, §17.4 tables): payee and category grow together up to a
/// maximum width each, so the category stays beside its payee and the rest of a wide window
/// lies before the account; their words end in an ellipsis.
const PAYEE_W: f32 = 180.0;
const CATEGORY_W: f32 = 170.0;
const ACCOUNT_W: f32 = 150.0;
const PAYEE_MAX: f32 = 22.0;
const CATEGORY_MAX: f32 = 18.0;

fn payee_col<E: Styled>(d: E) -> E {
    d.flex_1().min_w(px(PAYEE_W)).max_w(gpui::rems(PAYEE_MAX))
}

/// What is left of a wide row once payee and category have their maximum, before the account:
/// it grows only after them.
fn rest_col<E: Styled>(mut d: E) -> E {
    d.style().flex_grow = Some(0.001);
    d.style().flex_shrink = Some(1.0);
    d.style().flex_basis = Some(gpui::relative(0.).into());
    d
}

fn category_col<E: Styled>(d: E) -> E {
    d.flex_1()
        .min_w(px(CATEGORY_W))
        .max_w(gpui::rems(CATEGORY_MAX))
        .flex_shrink_0()
}

/// The date ("Sep 14") and amount columns in the window's UI font: up to six figures, an
/// estimate's "≈ −" (Coming up, semibold) or a sign (Recent, medium).
fn date_amount_widths(window: &Window, cx: &mut App) -> (gpui::Pixels, gpui::Pixels) {
    use crate::pages::columns::{Sample, Text, fit};
    let date = fit(Sample::ShortDay, Text::BASE, DATE_W, window, cx);
    let amount = fit(Sample::Estimate, Text::BASE_SEMIBOLD, AMOUNT_W, window, cx).max(fit(
        Sample::Amount,
        Text::BASE_SEMIBOLD,
        AMOUNT_W,
        window,
        cx,
    ));
    (date, amount)
}

/// The width Recent transactions' five columns need at least: with less, the category and the
/// account go under the payee (issue #32, L111).
fn recent_columns_width(
    date: gpui::Pixels,
    amount: gpui::Pixels,
    rem: gpui::Pixels,
) -> gpui::Pixels {
    // The list's padding and a row's on both sides, and the five gaps between the row's cells.
    let around = gpui::rems(2. * 0.25 + 2. * 0.5 + 5. * 0.75).to_pixels(rem);
    date + amount + px(PAYEE_W + CATEGORY_W + ACCOUNT_W) + around
}

impl OverviewPage {
    /// A press handler for `ui::on_press`: `f` runs on this page (#28).
    fn pressed(
        cx: &Context<Self>,
        f: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> impl Fn(&mut Window, &mut App) + 'static {
        let this = cx.entity().downgrade();
        move |window, cx| {
            this.update(cx, |this, cx| f(this, window, cx)).ok();
        }
    }

    fn card(id: &'static str, label: &'static str, cx: &App) -> gpui::Stateful<gpui::Div> {
        let t = tokens(cx);
        div()
            .id(id)
            .debug_selector(move || id.to_string())
            .role(Role::Region)
            .aria_label(label)
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .rounded_md()
            .border_1()
            .border_color(hsla(t.border))
            .bg(hsla(t.raised))
    }

    fn state_line(id: &'static str, words: String, failed: bool, cx: &App) -> impl IntoElement {
        let t = tokens(cx);
        div()
            .id(id)
            .role(if failed { Role::Alert } else { Role::Status })
            .aria_label(words.clone())
            .text_sm()
            .text_color(hsla(if failed { t.negative } else { t.text_secondary }))
            .child(words)
    }

    fn list_el(
        &self,
        list: List,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let focus = match list {
            List::Coming => &self.coming_focus,
            List::Recent => &self.recent_focus,
        };
        let focused = focus.contains_focused(window, cx);
        let (id, name) = match list {
            List::Coming => ("overview-coming-list", "Expected transactions"),
            List::Recent => ("overview-recent-list", "Recent transactions"),
        };
        div()
            .id(id)
            .role(Role::ListBox)
            .aria_label(format!("{name}, {} items", self.len(list)))
            .track_focus(focus)
            .key_context(LIST)
            .on_action(cx.listener(move |this, _: &SelectNext, _, cx| this.step(list, 1, cx)))
            .on_action(cx.listener(move |this, _: &SelectPrev, _, cx| this.step(list, -1, cx)))
            .on_action(cx.listener(move |this, _: &SelectFirst, _, cx| this.select(list, 0, cx)))
            .on_action(
                cx.listener(move |this, _: &SelectLast, _, cx| this.select(list, usize::MAX, cx)),
            )
            .on_action(
                cx.listener(move |this, _: &OpenItem, window, cx| this.open(list, window, cx)),
            )
            // Esc closes an open split card first, as the web's tooltip does.
            .on_action(cx.listener(move |this, _: &Dismiss, window, cx| {
                let keyboard = this.keyboard_split(window, cx);
                if this.split_cards.dismiss(keyboard.as_deref()) {
                    cx.notify();
                } else {
                    cx.propagate();
                }
            }))
            .flex()
            .flex_col()
            .p_1()
            .rounded_md()
            .border_2()
            .border_color(ui::focus_border(focused, cx))
            // Reading again: the rows stay, dimmed, until the answer (§17.4 Feedback).
            .when(self.refreshing.contains(&list), |d| d.opacity(0.6))
    }

    /// One row of a list: focusable by a click or assistive technology, glowing when changed.
    #[allow(clippy::too_many_arguments)]
    fn row_el(
        &self,
        list: List,
        ix: usize,
        n: usize,
        label: String,
        glow_id: Option<&str>,
        now: Instant,
        reduced_motion: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let t = tokens(cx);
        // Announced as selected only while its list has the focus: a list that lands with a
        // selected row pulls a screen reader away from where the person is.
        let focused = match list {
            List::Coming => &self.coming_focus,
            List::Recent => &self.recent_focus,
        }
        .contains_focused(window, cx);
        let selected = ix
            == match list {
                List::Coming => self.coming_sel,
                List::Recent => self.recent_sel,
            };
        let tint = glow_id
            .and_then(|id| self.glows.get(id, now))
            .map(|(_, s)| {
                hsla(t.accent).opacity(if reduced_motion {
                    0.22
                } else {
                    0.10 + 0.30 * s
                })
            });
        let prefix = match list {
            List::Coming => "overview-coming",
            List::Recent => "overview-recent",
        };
        div()
            .id(SharedString::from(format!("{prefix}-{ix}")))
            .debug_selector(move || format!("{prefix}-{ix}"))
            .role(Role::ListBoxOption)
            .aria_label(label)
            .aria_position_in_set(ix + 1)
            .aria_size_of_set(n)
            .aria_selected(selected && focused)
            .when(selected, |d| d.aria_active_descendant())
            .flex()
            .items_center()
            .gap_3()
            .px_2()
            .py_1()
            .rounded_md()
            .text_sm()
            .cursor_pointer()
            .when(selected, |d| d.bg(hsla(t.selected_row)))
            .when_some(tint, |d, c| d.bg(c))
            .hover(move |s| s.bg(hsla(t.selected_row)))
            .map(|d| {
                ui::on_press(
                    d,
                    Self::pressed(cx, move |this, window, cx| {
                        let focus = match list {
                            List::Coming => this.coming_focus.clone(),
                            List::Recent => this.recent_focus.clone(),
                        };
                        window.focus(&focus, cx);
                        this.select(list, ix, cx);
                        this.open(list, window, cx);
                    }),
                )
            })
            .on_a11y_action(AccessibleAction::Focus, {
                let this = cx.entity().downgrade();
                move |_, window, cx| {
                    this.update(cx, |this, cx| {
                        let focus = match list {
                            List::Coming => this.coming_focus.clone(),
                            List::Recent => this.recent_focus.clone(),
                        };
                        window.focus(&focus, cx);
                        this.select(list, ix, cx);
                    })
                    .ok();
                }
            })
    }

    fn header_el(&self, cx: &mut Context<Self>) -> impl IntoElement {
        use crate::kit::page_header::PageHeader;
        let feed = words::feed_line(
            &self
                .sync
                .connections()
                .iter()
                .map(|c| c.last_fetch_at.clone())
                .collect::<Vec<_>>(),
            sync_now::unix_now(),
        );
        let mut header = PageHeader::new("Overview");
        if let Some(day) = self.today.as_deref().map(words::long_date) {
            header = header.fact_el(div().id("overview-date").child(day));
        }
        // The bank feed line links to Settings › Connections, as the web's does; its exact time
        // is its tooltip and part of its name.
        if let Some((line, at)) = feed {
            let exact = at.and_then(crate::accounts::local_clock_words);
            let name = match &exact {
                Some(e) => format!("{line} ({e}), Connections"),
                None => format!("{line}, Connections"),
            };
            let mut b = ui::button("overview-feed", line.clone()).accessibility_label(name);
            if let Some(e) = exact {
                b = b.tooltip(e);
            }
            header = header.fact_el(ui::tagged(
                "overview-feed",
                ui::on_press(b, |w, cx| {
                    shell::navigate(
                        Route::Settings {
                            section: "connections".into(),
                        },
                        w,
                        cx,
                    )
                }),
            ));
        }
        if let Some(b) = self.sync.button() {
            header = header.action(ui::tagged(
                "page-sync-now",
                ui::on_press(b, Self::pressed(cx, |this, _, cx| this.sync_now(cx))),
            ));
        }
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(header)
            .when_some(self.connections_error.clone(), |d, e| {
                d.child(
                    crate::kit::notice::Notice::error(
                        "overview-feed-error",
                        "Could not load the bank connections. Check the connection to your server and try again.",
                    )
                    .details(e)
                    .action(
                        "Try again",
                        Self::pressed(cx, |this, _, cx| this.read(Read::Connections, cx)),
                    ),
                )
            })
            .children(self.sync.result_el(cx))
    }

    /// "Finish setting up" (O1): each open step with its reason and a link to it, Dismiss
    /// remembered; then "New bank accounts" (O5) naming each account waiting to be mapped.
    fn setup_el(&self, cx: &mut Context<Self>) -> Vec<gpui::AnyElement> {
        use crate::overview::checklist;
        let t = tokens(cx);
        let Some(setup) = &self.setup else {
            return Vec::new();
        };
        let mut out = Vec::new();
        if !self.checklist_dismissed && setup.checklist_open() {
            let items = setup.items.iter().map(|item| {
                let route = item.route.clone();
                let badge = |done: bool| {
                    div()
                        .px_1()
                        .rounded_sm()
                        .text_xs()
                        .border_1()
                        .border_color(hsla(if done { t.positive } else { t.warning }))
                        .text_color(hsla(if done { t.positive } else { t.warning }))
                        .child(if done { "done" } else { "to do" })
                };
                div()
                    .id(SharedString::from(format!("overview-step-{}", item.id)))
                    .role(Role::ListItem)
                    .aria_label(format!(
                        "{}, {}",
                        item.label,
                        if item.done { "done" } else { "to do" }
                    ))
                    .flex()
                    .flex_col()
                    .gap_1()
                    .text_sm()
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_2()
                            .child(badge(item.done))
                            .child(
                                div()
                                    .flex_1()
                                    .when(item.done, |d| {
                                        d.line_through().text_color(hsla(t.text_secondary))
                                    })
                                    .child(item.label.clone()),
                            )
                            .when(!item.done, |d| {
                                let id = step_link(item.id);
                                d.child(ui::tagged(
                                    id,
                                    ui::on_press(ui::button(id, item.action), move |w, cx| {
                                        shell::navigate(route.clone(), w, cx)
                                    }),
                                ))
                            }),
                    )
                    .when_some(item.detail.clone().filter(|_| !item.done), |d, detail| {
                        d.child(
                            div()
                                .text_xs()
                                .text_color(hsla(t.text_secondary))
                                .child(detail),
                        )
                    })
            });
            out.push(
                Self::card("overview-checklist", "Finish setting up", cx)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                ui::heading("overview-checklist-title", 2, "Finish setting up")
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .flex_1(),
                            )
                            .child(ui::tagged(
                                "overview-checklist-dismiss",
                                ui::on_press(
                                    ui::button("overview-checklist-dismiss", "Dismiss"),
                                    Self::pressed(cx, |this, _, cx| this.dismiss_checklist(cx)),
                                ),
                            )),
                    )
                    .child(div().text_sm().text_color(hsla(t.text_secondary)).child(
                        "These setup steps are still open on this instance. The card goes \
                             away when all are done.",
                    ))
                    .child(
                        div()
                            .id("overview-checklist-items")
                            .role(Role::List)
                            .flex()
                            .flex_col()
                            .gap_2()
                            .children(items),
                    )
                    .into_any_element(),
            );
        }
        let waiting = setup.new_accounts();
        if !waiting.is_empty() {
            let (title, sentence) = checklist::new_accounts_words(waiting.len());
            out.push(
                Self::card("overview-new-accounts", "New bank accounts", cx)
                    .child(
                        ui::heading("overview-new-accounts-title", 2, title)
                            .font_weight(gpui::FontWeight::SEMIBOLD),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(hsla(t.text_secondary))
                            .child(sentence),
                    )
                    .child(
                        div()
                            .id("overview-new-accounts-list")
                            .role(Role::List)
                            .flex()
                            .flex_col()
                            .children(waiting.iter().enumerate().map(|(i, a)| {
                                let name = match &a.bank {
                                    Some(b) => format!("{} · {b}", a.name),
                                    None => a.name.clone(),
                                };
                                div()
                                    .id(("overview-new-account", i))
                                    .role(Role::ListItem)
                                    .aria_label(name.clone())
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .justify_between()
                                    .gap_2()
                                    .py_1()
                                    .border_t_1()
                                    .border_color(hsla(t.border))
                                    .text_sm()
                                    .child(div().min_w_0().child(name))
                                    .child(ui::on_press(
                                        ui::button(
                                            SharedString::from(format!("overview-map-{i}")),
                                            "Map or ignore",
                                        ),
                                        |w, cx| {
                                            shell::navigate(
                                                Route::Settings {
                                                    section: "connections".into(),
                                                },
                                                w,
                                                cx,
                                            )
                                        },
                                    ))
                            })),
                    )
                    .into_any_element(),
            );
        }
        out
    }

    fn unvested_el(&self, this: gpui::WeakEntity<Self>, cx: &App) -> Option<gpui::AnyElement> {
        let t = tokens(cx);
        if let Load::Failed(e) = &self.potential {
            return Some(
                Self::state_line(
                    "overview-unvested-error",
                    format!("Unvested values unavailable: {e}"),
                    true,
                    cx,
                )
                .into_any_element(),
            );
        }
        let u = words::unvested(self.potential.ready()?)?;
        let open = self.unvested_open;
        let figure = |label: &str, value: String, small: bool| {
            div()
                .flex()
                .flex_wrap()
                .justify_between()
                .gap_2()
                .when(small, |d| d.text_xs())
                .child(
                    div()
                        .text_color(hsla(t.text_secondary))
                        .child(label.to_string()),
                )
                .child(div().font_weight(gpui::FontWeight::SEMIBOLD).child(value))
        };
        Some(
            div()
                .id("overview-unvested")
                .role(Role::Group)
                .aria_label("Including unvested")
                .flex()
                .flex_col()
                .gap_1()
                .pt_2()
                .border_t_1()
                .border_color(hsla(t.border))
                .text_sm()
                .child(figure("Including unvested", u.net_worth.clone(), false))
                .child(figure("Assets including unvested", u.assets.clone(), true))
                .when(u.incomplete, |d| {
                    d.child(
                        div()
                            .text_xs()
                            .text_color(hsla(t.warning))
                            .child("Valuation incomplete"),
                    )
                })
                .when_some(u.stale.clone(), |d, s| {
                    d.child(div().text_xs().text_color(hsla(t.warning)).child(s))
                })
                .child(
                    div().flex().child(ui::tagged(
                        "overview-unvested-toggle",
                        ui::button("overview-unvested-toggle", u.summary.clone())
                            .accessibility_label(format!(
                                "{}, {}",
                                u.summary,
                                if open { "expanded" } else { "collapsed" }
                            ))
                            .selected(open)
                            .map(|b| {
                                ui::on_press(b, move |_, cx| {
                                    this.update(cx, |this, cx| {
                                        this.unvested_open = !this.unvested_open;
                                        this.unvested.update(cx, |_, cx| cx.notify());
                                        cx.notify();
                                    })
                                    .ok();
                                })
                            }),
                    )),
                )
                .when(open, |d| {
                    d.children(u.details.iter().map(|line| {
                        div()
                            .text_xs()
                            .text_color(hsla(t.text_secondary))
                            .child(line.clone())
                    }))
                })
                .into_any_element(),
        )
    }

    fn coming_el(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = tokens(cx);
        let now = Instant::now();
        let reduced_motion = crate::appearance::Appearance::global(cx).reduced_motion;
        let agent = agent_panel::agent_name(cx).to_string();
        let items = self.coming_items();
        let n = items.len();
        let (date_w, amount_w) = date_amount_widths(window, cx);
        let mut list = self.list_el(List::Coming, window, cx);
        for (ix, item) in items.iter().enumerate() {
            let label = self.coming_label(item);
            let el = match item {
                Coming::Row(i) => {
                    let tx = &self.rows(List::Coming)[*i];
                    let view = words::across_accounts(tx, &self.names);
                    let estimate = self.estimate(tx);
                    let label = self.with_glow(label, &tx.id, &agent, now);
                    let previous = self
                        .glows
                        .get(&tx.id, now)
                        .map(|(g, _)| g.previous.clone())
                        .unwrap_or_default();
                    let amount = words::amount_words(view.amount.as_ref(), estimate);
                    let colour = if estimate {
                        t.text_secondary
                    } else if view.amount.as_ref().is_some_and(Amount::is_positive) {
                        t.positive
                    } else {
                        t.text
                    };
                    self.row_el(
                        List::Coming,
                        ix,
                        n,
                        label,
                        Some(&tx.id),
                        now,
                        reduced_motion,
                        window,
                        cx,
                    )
                    .child(
                        div()
                            .w(date_w)
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .text_color(hsla(t.text_secondary))
                            .children(
                                previous
                                    .date
                                    .as_deref()
                                    .map(|d| div().line_through().child(words::short_day(d))),
                            )
                            .child(words::short_day(&tx.date)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_wrap()
                            .items_baseline()
                            .gap_x_2()
                            .children(previous.payee.clone().map(|p| {
                                div()
                                    .line_through()
                                    .text_color(hsla(t.text_secondary))
                                    .child(p)
                            }))
                            .child(self.row_name(tx))
                            .children(self.account_name(tx).map(|a| {
                                div().text_xs().text_color(hsla(t.text_secondary)).child(a)
                            })),
                    )
                    .child(
                        div()
                            .min_w(amount_w)
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .flex()
                            .justify_end()
                            .gap_1()
                            .children(previous.amount.as_ref().map(|a| {
                                div()
                                    .line_through()
                                    .text_color(hsla(t.text_secondary))
                                    .child(a.display())
                            }))
                            .child(
                                div()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(hsla(colour))
                                    .child(amount),
                            ),
                    )
                }
                Coming::Forecast(i) => {
                    let (words, warn) = self.forecast_words(*i).unwrap_or_default();
                    self.row_el(
                        List::Coming,
                        ix,
                        n,
                        label,
                        None,
                        now,
                        reduced_motion,
                        window,
                        cx,
                    )
                    .text_color(hsla(if warn { t.warning } else { t.text_secondary }))
                    .when(warn, |d| d.font_weight(gpui::FontWeight::MEDIUM))
                    // A long line wraps inside the card.
                    .child(div().flex_1().min_w_0().child(words))
                }
            };
            list = list.child(el);
        }
        let state = match &self.expected {
            Load::Failed(e) => Some((format!("Could not load expected transactions: {e}"), true)),
            Load::Loading | Load::Idle if self.source.is_some() => {
                Some(("Loading expected transactions…".to_string(), false))
            }
            Load::Ready(rows) if rows.is_empty() => Some((
                format!(
                    "Nothing expected in the next {} days. Scheduled bills and paychecks show here.",
                    words::COMING_UP_DAYS
                ),
                false,
            )),
            _ => None,
        };
        Self::card("overview-coming", "Coming up", cx)
            .flex_1()
            .min_w(px(320.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        ui::heading("overview-coming-title", 2, "Coming up")
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .flex_1(),
                    )
                    .child(ui::tagged(
                        "overview-bills",
                        ui::on_press(
                            ui::button("overview-bills", "Bills & income"),
                            |window, cx| shell::navigate(Route::BillsAndIncome, window, cx),
                        ),
                    )),
            )
            .when_some(state, |d, (w, failed)| {
                d.child(Self::state_line("overview-coming-state", w, failed, cx))
            })
            .when(matches!(&self.schedules, Load::Failed(_)), |d| {
                let Load::Failed(e) = &self.schedules else {
                    return d;
                };
                d.child(Self::state_line(
                    "overview-schedules-error",
                    format!("Could not load schedules: {e}"),
                    true,
                    cx,
                ))
            })
            .when(n > 0, |d| d.child(list))
    }

    fn recent_el(&mut self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = tokens(cx);
        let now = Instant::now();
        let reduced_motion = crate::appearance::Appearance::global(cx).reduced_motion;
        let agent = agent_panel::agent_name(cx).to_string();
        let pins = store::global(cx)
            .map(|s| s.read(cx).pins.clone())
            .unwrap_or_default();
        let keyboard = self.keyboard_split(window, cx);
        self.split_cards.sync(keyboard.as_deref(), "overview", cx);
        let rows = self.rows(List::Recent).to_vec();
        let rows = &rows;
        let n = rows.len();
        let (date_w, amount_w) = date_amount_widths(window, cx);
        let needed = recent_columns_width(date_w, amount_w, window.rem_size());
        // The width of the last frame; the canvas under the rows draws again when this frame's
        // calls for the other layout.
        let stacked = self.recent_width.get().is_some_and(|w| w < needed);
        let width = self.recent_width.clone();
        let page = cx.entity().downgrade();
        let mut list = self
            .list_el(List::Recent, window, cx)
            .relative()
            .track_scroll(&self.recent_bounds)
            .child(
                div()
                    .flex()
                    .gap_3()
                    .px_2()
                    .text_xs()
                    .text_color(hsla(t.text_secondary))
                    .child(div().w(date_w).flex_shrink_0().child("Date"))
                    .map(|d| {
                        if stacked {
                            return d.child(div().flex_1().min_w_0().child("Payee"));
                        }
                        d.child(payee_col(div()).child("Payee"))
                            .child(category_col(div()).child("Category"))
                            .child(rest_col(div()))
                            .child(div().w(px(ACCOUNT_W)).flex_shrink_0().child("Account"))
                    })
                    .child(
                        div()
                            .w(amount_w)
                            .flex_shrink_0()
                            .flex()
                            .justify_end()
                            .child("Amount"),
                    ),
            );
        for (ix, tx) in rows.iter().enumerate() {
            let view = words::across_accounts(tx, &self.names);
            let name = self.row_name(tx);
            let transfer_named = tx.split_lines == 0 && view.transfer.is_some();
            // The second line: a transfer's payee and memo, any other row's memo (purser#1487).
            let under = if transfer_named {
                words::transfer_second_line(tx.payee.as_deref(), tx.memo.as_deref(), &name)
            } else {
                tx.memo.clone().filter(|m| !m.trim().is_empty())
            };
            let label = self.with_glow(self.recent_label(tx), &tx.id, &agent, now);
            let previous = self
                .glows
                .get(&tx.id, now)
                .map(|(g, _)| g.previous.clone())
                .unwrap_or_default();
            let by_agent = self.glows.get(&tx.id, now).is_some_and(|(g, _)| g.by_agent);
            let category = self.category(tx);
            let pin = pins.get(&tx.id).cloned();
            let amount = words::amount_words(view.amount.as_ref(), false);
            let positive = view.amount.as_ref().is_some_and(Amount::is_positive);
            let split_cell = match &category {
                // Not a control here: a dotted underline says the text has more, and the card
                // opens on hover and on the row's keyboard focus (decision 210).
                Some((text, Some(card))) => {
                    let get: fn(&mut Self) -> &mut SplitCards = |p| &mut p.split_cards;
                    let track = ix == self.recent_sel || self.split_cards.hovering(&tx.id);
                    let overlay =
                        self.split_cards
                            .overlay(&tx.id, keyboard.as_deref(), card, "", get, cx);
                    Some(
                        self.split_cards
                            .trigger(
                                &tx.id,
                                div()
                                    .id(SharedString::from(format!("overview-recent-split-{ix}")))
                                    .debug_selector(move || format!("overview-recent-split-{ix}"))
                                    .border_b_1()
                                    .border_dashed()
                                    .child(text.clone()),
                                track,
                                get,
                                cx,
                            )
                            .children(overlay),
                    )
                }
                _ => None,
            };
            // A long category ends in an ellipsis, its words whole in the tooltip (#49).
            let tip = match &category {
                Some((text, None)) => Some(SharedString::from(text.to_string())),
                _ => None,
            };
            let has_category = category.is_some() || tx.needs_review;
            let cat_el = div()
                .id(SharedString::from(format!("overview-recent-category-{ix}")))
                .debug_selector(move || format!("overview-recent-category-{ix}"))
                .map(|d| {
                    if stacked {
                        d.min_w_0()
                    } else {
                        category_col(d)
                    }
                })
                .flex()
                .flex_wrap()
                .gap_1()
                .when_some(tip, |d, tip| {
                    d.overflow_hidden().tooltip(move |w, cx| {
                        gpui_component::tooltip::Tooltip::new(tip.clone()).build(w, cx)
                    })
                })
                .map(|d| match category.clone() {
                    Some((_, Some(_))) => d.children(split_cell),
                    Some((text, None)) => {
                        d.child(div().min_w_0().max_w_full().truncate().child(text))
                    }
                    None if !tx.needs_review => d.child("—"),
                    None => d,
                })
                .when(tx.needs_review, |d| {
                    d.child(
                        div()
                            .px_1()
                            .rounded_sm()
                            .text_xs()
                            .border_1()
                            .border_color(hsla(t.warning))
                            .text_color(hsla(t.warning))
                            .child("Needs review"),
                    )
                });
            let account: SharedString = self.account_name(tx).unwrap_or_else(|| "—".into()).into();
            let account_el = div()
                .id(SharedString::from(format!("overview-recent-account-{ix}")))
                .debug_selector(move || format!("overview-recent-account-{ix}"))
                .map(|d| {
                    if stacked {
                        d.min_w_0()
                    } else {
                        d.w(px(ACCOUNT_W)).flex_shrink_0()
                    }
                })
                .truncate()
                .text_color(hsla(t.text_secondary))
                .tooltip({
                    let account = account.clone();
                    move |w, cx| gpui_component::tooltip::Tooltip::new(account.clone()).build(w, cx)
                })
                .child(account);
            let (beside, below) = if stacked {
                (None, Some((cat_el, account_el)))
            } else {
                (Some((cat_el, account_el)), None)
            };
            list =
                list.child(
                    self.row_el(
                        List::Recent,
                        ix,
                        n,
                        label,
                        Some(&tx.id),
                        now,
                        reduced_motion,
                        window,
                        cx,
                    )
                    .child(
                        div()
                            .w(date_w)
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .text_color(hsla(t.text_secondary))
                            .children(
                                previous
                                    .date
                                    .as_deref()
                                    .map(|d| div().line_through().child(words::short_day(d))),
                            )
                            .child(words::short_day(&tx.date)),
                    )
                    .child(
                        div()
                            .map(|d| {
                                if stacked {
                                    d.flex_1().min_w_0()
                                } else {
                                    payee_col(d)
                                }
                            })
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap_2()
                                    .when_some(Self::schedule_mark(tx), |d, m| {
                                        // Its explainer under the pointer and while the icon
                                        // itself holds the focus (L61, S8).
                                        let focus = self.schedule_focus.handle(&tx.id, cx);
                                        d.child(crate::pages::register_row::schedule_icon(
                                            format!("overview-recent-{ix}-schedule"),
                                            &m,
                                            Some(&focus),
                                            window,
                                            cx,
                                        ))
                                    })
                                    // The agent's pin is its icon (O4), named for a screen reader.
                                    .when_some(pin, |d, thread| {
                                        d.child(crate::pages::register_row::pin_icon(
                                            format!("overview-pin-{ix}"),
                                            &name,
                                            thread,
                                            cx,
                                        ))
                                    })
                                    .children(previous.payee.clone().map(|p| {
                                        div()
                                            .line_through()
                                            .text_color(hsla(t.text_secondary))
                                            .child(p)
                                    }))
                                    .child(
                                        div()
                                            .font_weight(gpui::FontWeight::MEDIUM)
                                            .child(name.clone()),
                                    )
                                    .when(by_agent, |d| {
                                        d.child(
                                            div()
                                                .px_1()
                                                .text_xs()
                                                .rounded_sm()
                                                .border_1()
                                                .border_color(hsla(t.agent))
                                                .text_color(hsla(t.agent))
                                                .child(agent.clone()),
                                        )
                                    })
                                    // Pending beside the payee, so the amounts stay in line (O4).
                                    .when(tx.status == "pending", |d| {
                                        d.child(
                                            div()
                                                .px_1()
                                                .rounded_sm()
                                                .text_xs()
                                                .border_1()
                                                .border_color(hsla(t.border))
                                                .text_color(hsla(t.text_secondary))
                                                .child("Pending"),
                                        )
                                    }),
                            )
                            .children(under.map(|u| {
                                div().text_xs().text_color(hsla(t.text_secondary)).child(u)
                            }))
                            .when_some(below, |d, (category, account)| {
                                d.child(
                                    div()
                                        .flex()
                                        .flex_wrap()
                                        .items_center()
                                        .gap_x_1()
                                        .text_xs()
                                        .text_color(hsla(t.text_secondary))
                                        .when(has_category, |d| {
                                            // The dot stays with the category where the
                                            // account goes on to the next line.
                                            d.child(
                                                div()
                                                    .flex()
                                                    .gap_1()
                                                    .min_w_0()
                                                    .child(category)
                                                    .child("·"),
                                            )
                                        })
                                        .child(account),
                                )
                            }),
                    )
                    .when_some(beside, |d, (category, account)| {
                        d.child(category).child(rest_col(div())).child(account)
                    })
                    .child(
                        div()
                            .debug_selector(move || format!("overview-recent-amount-{ix}"))
                            .min_w(amount_w)
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .flex()
                            .justify_end()
                            .items_center()
                            .gap_1()
                            .children(previous.amount.as_ref().map(|a| {
                                div()
                                    .line_through()
                                    .text_color(hsla(t.text_secondary))
                                    .child(a.display())
                            }))
                            .child(
                                div()
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .when(positive, |d| d.text_color(hsla(t.positive)))
                                    .child(amount),
                            ),
                    ),
                );
        }
        // Last, so that the rows keep their places under the head (`reveal_recent`).
        let list = list.child(
            gpui::canvas(
                move |bounds, window, _| {
                    width.set(Some(bounds.size.width));
                    if (bounds.size.width < needed) != stacked {
                        // A notify while the page draws is not heard: on the next frame.
                        window.on_next_frame(move |_, cx| {
                            page.update(cx, |_, cx| cx.notify()).ok();
                        });
                    }
                },
                |_, _, _, _| {},
            )
            .absolute()
            .size_full(),
        );
        let state = match &self.recent {
            Load::Failed(e) => Some((format!("Could not load recent transactions: {e}"), true)),
            Load::Loading | Load::Idle if self.source.is_some() => {
                Some(("Loading recent transactions…".to_string(), false))
            }
            Load::Idle => Some((
                "Recent transactions appear here once you are signed in.".to_string(),
                false,
            )),
            Load::Ready(rows) if rows.is_empty() => Some((
                "No transactions yet. Connect a bank feed or import a file to see them here."
                    .to_string(),
                false,
            )),
            _ => None,
        };
        Self::card("overview-recent", "Recent transactions", cx)
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(
                        ui::heading("overview-recent-title", 2, "Recent transactions")
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .flex_1(),
                    )
                    .child(ui::tagged(
                        "overview-transactions",
                        ui::on_press(
                            ui::button("overview-transactions", "All transactions"),
                            |w, cx| {
                                shell::navigate(
                                    Route::Transactions {
                                        query: String::new(),
                                    },
                                    w,
                                    cx,
                                )
                            },
                        ),
                    ))
                    .when(n == 0, |d| {
                        d.child(ui::on_press(
                            ui::button("overview-import", "Import"),
                            |w, cx| shell::navigate(Route::Import, w, cx),
                        ))
                    }),
            )
            .when_some(state, |d, (w, failed)| {
                d.child(Self::state_line("overview-recent-state", w, failed, cx))
            })
            .when(n > 0, |d| d.child(list))
    }
}

impl OverviewPage {
    /// Which of the page's parts (its scroll container's children: 1 Net worth, 2 Needs
    /// attention, 3 Spending and Coming up, 4 Recent transactions) holds the focus.
    fn focused_part(&self, window: &Window, cx: &App) -> Option<usize> {
        let has = |h: FocusHandle| h.contains_focused(window, cx);
        if has(self.net_worth.focus_handle(cx)) {
            Some(1)
        } else if has(self.attention.focus_handle(cx))
            || self.attention.read(cx).panel_focused(window)
        {
            Some(2)
        } else if self
            .spending
            .as_ref()
            .is_some_and(|s| has(s.focus_handle(cx)))
            || has(self.coming_focus.clone())
        {
            Some(3)
        } else if has(self.recent_focus.clone()) {
            Some(4)
        } else {
            None
        }
    }
}

impl Render for OverviewPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // A part that has just taken the focus comes into view (a part below the fold reached
        // with Tab, or focused by a screen reader).
        let part = self.focused_part(window, cx);
        if part != self.focused_part {
            self.focused_part = part;
            if part == Some(4) {
                self.reveal_recent();
            } else if let Some(ix) = part {
                self.scroll.scroll_to_item(ix);
            }
        }
        let offers_sync = self.sync.offers();
        let setup = self.setup_el(cx);
        div()
            .id("page")
            .role(Role::Main)
            .aria_label("Overview")
            .key_context("Overview")
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .flex()
            .flex_col()
            .gap_3()
            .p_4()
            .when(offers_sync, |d| {
                d.on_action(cx.listener(|this, _: &SyncAct, _, cx| this.sync_now(cx)))
            })
            .child(self.header_el(cx))
            .children(setup)
            .child(
                div()
                    .id("overview-net-worth")
                    .flex()
                    .flex_col()
                    .child(self.net_worth.clone()),
            )
            .child(self.attention.clone())
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_3()
                    .children(self.spending.clone().map(|s| {
                        div()
                            .id("overview-spending")
                            .flex_1()
                            .min_w(px(320.))
                            .child(s)
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .gap_2()
                                    .child(ui::on_press(
                                        ui::button("overview-report", "View spending"),
                                        |w, cx| shell::navigate(Route::Spending, w, cx),
                                    ))
                                    .child(ui::on_press(
                                        ui::button("overview-budgets", "Budgets"),
                                        |w, cx| shell::navigate(Route::Budgets, w, cx),
                                    )),
                            )
                    }))
                    .child(self.coming_el(window, cx)),
            )
            .child(self.recent_el(window, cx))
    }
}
