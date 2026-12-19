//! The account page (issue #7): the header (breadcrumb, name, facts line, Sync now), the
//! balance summary band, the Balance chart, and the register with its views (All activity, Not
//! cleared, Upcoming), search, filters, Add transaction, its rows (cleared mark, date, payee and
//! tags, category, amount, balance, history and the row's menu) and the page footer
//! ("Showing 1–200 of 50,000 transactions").
//!
//! - **Reads a page at a time** ([`crate::register::window`]): the list is as long as the
//!   read's total and only the pages in view are read, so a 50,000-row account opens with one
//!   request (its first 50 rows) and a visit never reloads the whole account.
//! - **Reads only what is its own** (issue #33, [`shared`]): the lists every row needs are the
//!   app's, read once and kept live; a row's recommended transfer is its own open card
//!   (`transfer_card`, purser#1491), so no read pairs the ledger; and an account opened again shows the rows kept from its last visit at
//!   once, then reads its first page again and glows what changed meanwhile.
//! - **Live** (DESIGN.md §4): the page subscribes to the first page and to the pages in view
//!   (L46), merges each answer by row id and glows what changed ([`live::glow::Glows`]).
//! - **The agent** (issue #8): the focused row, or the rows added with Shift+J/K or
//!   Shift-click (up to 20), are what the agent is asked about, with the register's filters;
//!   the row menu starts with Ask and Have it change; rows an agent's change request names are
//!   read again and glow with the agent's name.
//! - **Panels** (L47): a row's forms (edit, override, void, accept, split, history, Mark paid,
//!   Link transfer) open in a side sheet beside the register; its menu opens over the row.
//!
//! Drawing is in [`view`]; the reusable row editor (category picker, split editor) is
//! [`crate::pages::editor`].

pub(crate) mod shared;
mod view;
pub(crate) use view::{compact_row_width, register_inset};

use crate::agent::{api, store};
use crate::bench::{self, Phase, Recorder};
use crate::bills::Failure;
use crate::charts::{ChartEvent, ChartView, Opened, Request, read::BalanceQuery, read::Day};
use crate::commands::CommandId;
use crate::live::{self, LiveEvent, glow::Glows};
use crate::nav::Route;
use crate::pages::Page;
use crate::pages::editor::{SplitEditor, SplitEditorEvent};
use crate::register::forms::{self, AddDraft, EditDraft, Request as Write, SplitDraft, VoidDraft};
use crate::register::locate::{self, Seek, Step};
use crate::register::rows::{self, Action, Decision, Names, RowView};
use crate::register::views::{Filters, Shown, View};
use crate::register::window::{PAGE, Paged};
use crate::register::wire::{
    AccountDetail, History, Named, ProposedMatch, TransferCandidate, Tx, TxPage, list,
};
use crate::register::{Backend, synthetic, words};
use crate::report;
use crate::shell::agent_panel::{self, Anchor, AskKind};
use crate::shell::state::AppState;
use gpui::{
    App, AppContext as _, Context, Entity, FocusHandle, Focusable, Global, ScrollStrategy,
    Subscription as GpuiSubscription, Task, UniformListScrollHandle, Window, point, px,
};
use gpui_component::input::{InputEvent, InputState};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub use crate::pages::register_row::ROW_HEIGHT;

/// The register's own height besides its rows: the column heads (28 px) and its border.
pub(crate) const REGISTER_CHROME: f32 = 30.0;

/// The parts above the register, as items of their region (`account-top`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TopPart {
    Chart,
    Controls,
}
/// The search queries once typing pauses this long (the web's 250 ms).
const SEARCH_DEBOUNCE: Duration = Duration::from_millis(250);
/// The pages in view are subscribed once the scroll rests this long.
const LIVE_SETTLE: Duration = Duration::from_millis(400);
/// Pages in view subscribed at most, besides the first page.
const LIVE_PAGES: usize = 3;

/// Send a request through the page's backend and hand the answer back on the UI thread.
pub(crate) fn send<T: 'static>(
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
            cx.spawn(async move |weak, cx| {
                weak.update(cx, |this, cx| done(this, r, cx)).ok();
            })
            .detach();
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
struct SyntheticGlobal(Arc<Mutex<synthetic::Synthetic>>);
impl Global for SyntheticGlobal {}

pub(crate) fn backend(
    synthetic: bool,
    rows: usize,
    api: Option<Arc<crate::grant::Grant>>,
    cx: &mut App,
) -> Option<Backend> {
    if synthetic {
        if cx.try_global::<SyntheticGlobal>().is_none() {
            cx.set_global(SyntheticGlobal(Arc::new(Mutex::new(
                synthetic::Synthetic::new(rows),
            ))));
        }
        return Some(Backend::Synthetic(cx.global::<SyntheticGlobal>().0.clone()));
    }
    api.map(Backend::Server)
}

struct BenchRun {
    recorder: Recorder,
    out: PathBuf,
    exit: bool,
    seed: u64,
}

/// A row's history in lines, and the note when its start may be missing.
pub(crate) type HistoryRead = (Vec<words::HistoryLine>, Option<String>);

/// A row's side sheet (L47).
pub(crate) enum Sheet {
    History {
        name: String,
        lines: Option<Result<HistoryRead, String>>,
    },
    Edit {
        inputs: [Entity<InputState>; 4],
    },
    Override {
        inputs: [Entity<InputState>; 2],
    },
    Void {
        draft: VoidDraft,
        reason: crate::pages::bills::widgets::Choice,
        duplicate: crate::pages::bills::widgets::Choice,
        note: Entity<InputState>,
        candidates: Option<Vec<Tx>>,
    },
    Accept {
        note: Entity<InputState>,
    },
    Split {
        editor: Entity<SplitEditor>,
    },
    MarkPaid {
        /// The bank rows that may pay it (an account with a feed); None while they load.
        candidates: Option<Vec<Tx>>,
        picked: usize,
        /// Find transfer (a manual transfer's bank row), not Mark paid.
        transfer: bool,
    },
    LinkTransfer {
        auto: bool,
    },
    /// The row's memo on its own (purser#1487).
    Memo {
        input: Entity<InputState>,
    },
    /// Find transfer…: the row's pairs over its whole history; None while they load.
    FindPairs {
        found: Option<Result<Vec<TransferCandidate>, String>>,
    },
}

impl Sheet {
    pub(crate) fn title(&self) -> &'static str {
        match self {
            Sheet::History { .. } => "History",
            Sheet::Edit { .. } => "Edit this entry",
            Sheet::Override { .. } => "Override this occurrence",
            Sheet::Void { .. } => "Void this transaction",
            Sheet::Accept { .. } => "Accept the reconciliation adjustment",
            Sheet::Split { .. } => "Split",
            Sheet::MarkPaid {
                transfer: false, ..
            } => "Mark paid",
            Sheet::MarkPaid { transfer: true, .. } => "Find transfer",
            Sheet::LinkTransfer { .. } => "Link transfer",
            Sheet::FindPairs { .. } => "Find transfer",
            Sheet::Memo { .. } => "Memo",
        }
    }

    pub(crate) fn key(&self) -> &'static str {
        match self {
            Sheet::History { .. } => "history",
            Sheet::Edit { .. } => "edit",
            Sheet::Override { .. } => "override",
            Sheet::Void { .. } => "void",
            Sheet::Accept { .. } => "accept",
            Sheet::Split { .. } => "split",
            Sheet::MarkPaid { .. } => "paid",
            Sheet::LinkTransfer { .. } => "link",
            Sheet::FindPairs { .. } => "find-pairs",
            Sheet::Memo { .. } => "memo",
        }
    }
}

/// The row menu's items: the agent's two first, then History, then the row's own actions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MenuItem {
    Ask,
    Change,
    History,
    Category,
    Act(Action),
}

pub(crate) struct Menu {
    pub ix: usize,
    pub items: Vec<MenuItem>,
    pub selected: usize,
    pub focus: FocusHandle,
}

/// The Add transaction form.
pub(crate) struct AddForm {
    pub draft: AddDraft,
    pub inputs: [Entity<InputState>; 4],
    pub category: crate::pages::editor::CategoryPicker,
    pub busy: bool,
    pub error: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Sync {
    Idle,
    Running,
    Done(String),
    Failed(String),
}

pub struct AccountPage {
    pub(crate) route: Route,
    pub(crate) state: Entity<AppState>,
    pub(crate) focus: FocusHandle,
    pub(crate) scroll: UniformListScrollHandle,
    /// The register is the page's one scroll region (#50, L55); everything above it stays put.
    /// Only a window too short for the parts above a few rows scrolls them, on their own.
    pub(crate) top_scroll: gpui::ScrollHandle,
    /// Where the chart and the register were drawn (their bounds, last frame), for
    /// [`AccountPage::fit_chart`].
    pub(crate) chart_box: gpui::ScrollHandle,
    pub(crate) register_box: gpui::ScrollHandle,
    /// The person's choice (shown or hidden), remembered between runs (`register::layout`);
    /// until they make one, the window decides.
    pub(crate) chart_choice: Option<bool>,
    /// The window is too short for the chart and the register's eight rows.
    pub(crate) chart_short: bool,
    /// Whether the chart was drawn last frame, and with its read.
    pub(crate) chart_drawn: bool,
    pub(crate) chart_loaded: bool,
    /// The chart's height once drawn with its read.
    pub(crate) chart_height: Option<f32>,
    /// What the report last said about the chart (`chart_shown`).
    chart_reported: Option<bool>,
    /// The part above the register that had the focus when the page was last drawn.
    top_focus: Option<TopPart>,
    pub(crate) backend: Option<Backend>,
    pub(crate) today: String,
    pub(crate) detail: Option<AccountDetail>,
    pub(crate) detail_error: Option<String>,
    pub(crate) categories: Vec<Named>,
    pub(crate) accounts: Vec<Named>,
    pub(crate) names: Names,
    pub(crate) candidates: Vec<TransferCandidate>,
    pub(crate) proposed: Vec<ProposedMatch>,
    pub(crate) ai_configured: bool,
    pub(crate) connection: Option<crate::accounts::ApiConnection>,
    pub(crate) sync: Sync,
    pub(crate) review_count: i64,
    pub(crate) filters: Filters,
    pub(crate) search: Entity<InputState>,
    pub(crate) dates: [Entity<InputState>; 2],
    pub(crate) search_timer: Option<Task<()>>,
    pub(crate) help_open: bool,
    pub(crate) paged: Paged,
    /// The lists every account page shares and the kept registers (issue #33).
    shared: Entity<shared::Shared>,
    /// The header's type icon: a tab stop that names the type while focused (purser#1489, L58).
    pub(crate) type_focus: FocusHandle,
    load_started: Instant,
    pub(crate) chart: Option<Entity<ChartView>>,
    /// The day a chart day opened (the dates are set to it); "Show all days" clears it.
    pub(crate) day_filter: Option<Day>,
    /// The date fields show the filter's dates on the next frame (a chart day set them).
    pub(crate) dates_pending: bool,
    /// The register takes the focus on the next frame (a form that had it closed).
    pub(crate) refocus: bool,
    pub(crate) selected: usize,
    pub(crate) extra: Vec<usize>,
    pending_reveal: Option<String>,
    /// A row being found past the held pages (a search result, an answer's reference).
    seek: Option<Seek>,
    /// The row the register was filtered to its day for, when finding it by position failed.
    day_reveal: Option<String>,
    recent: HashMap<String, (live::glow::Previous, Instant)>,
    pub(crate) glows: Glows,
    glow_timer: Option<Task<()>>,
    /// Page index → its live subscription (the first page and the pages in view).
    live: Vec<(usize, live::Subscription)>,
    live_timer: Option<Task<()>>,
    visible: Range<usize>,
    bench: Option<BenchRun>,
    pub(crate) menu: Option<Menu>,
    /// The open side sheet: its row's id and what it holds.
    pub(crate) sheet: Option<(String, Sheet)>,
    pub(crate) sheet_busy: bool,
    pub(crate) sheet_error: Option<String>,
    pub(crate) sheet_focus: FocusHandle,
    pub(crate) adding: Option<AddForm>,
    /// The row whose category picker is open.
    pub(crate) picking: Option<(String, crate::pages::editor::CategoryPicker)>,
    /// "Saved.", "Transaction edit saved." …: the line under the filters.
    pub(crate) saved: Option<String>,
    pub(crate) error: Option<String>,
    /// A posted row recategorized here: its previous category, for "Changed from X · Undo".
    pub(crate) corrected: HashMap<String, String>,
    /// The AI's answer for a row, in words.
    pub(crate) ai_words: HashMap<String, String>,
    /// A question before an action runs (Unlink, Skip, Delete).
    pub(crate) confirm: Option<(String, Action, &'static str)>,
    pub(crate) confirm_cancel: FocusHandle,
    pub(crate) confirm_ok: FocusHandle,
    /// The split card a split row shows on hover and keyboard focus (decision 210).
    pub(crate) split_cards: crate::pages::split_card::SplitCards,
    /// The register's date, amount and balance columns, measured from the UI font as the list
    /// draws (L52).
    pub(crate) cols: crate::pages::columns::RowWidths,
    /// The layout the column heads were drawn with this frame (narrow or whole); the rows use it.
    pub(crate) heads_compact: std::cell::Cell<bool>,
    /// How many page reads the register has started (the in-process tests count them).
    page_reads: usize,
    _subscriptions: Vec<GpuiSubscription>,
}

impl AccountPage {
    pub fn new(
        route: Route,
        state: Entity<AppState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let config = state.read(cx).config.clone();
        let chart_choice = config
            .config_dir
            .as_deref()
            .and_then(crate::register::layout::load_chart_choice);
        let shared = shared::shared(&state, cx);
        // Leaving the page keeps its register for the account's next visit.
        cx.on_release(|this: &mut Self, cx| this.keep_register(cx))
            .detach();
        let mut subs = vec![
            cx.observe(&state, |this, _, cx| this.maybe_start(cx)),
            cx.observe(&shared, |this, _, cx| this.take_lists(cx)),
            cx.subscribe(&live::hub(cx), |this, _, ev: &LiveEvent, cx| {
                this.on_live(ev, cx)
            }),
        ];
        let account_id = match &route {
            Route::Account { id, .. } => id.clone(),
            _ => String::new(),
        };
        let chart = (!account_id.is_empty()).then(|| {
            let account_type = state
                .read(cx)
                .session
                .account(&account_id)
                .map(|a| a.account_type.clone())
                .unwrap_or_default();
            let request = Request::Balance {
                account_id: account_id.clone(),
                query: BalanceQuery::default_for(&account_type, false),
            };
            let state = state.clone();
            let chart = cx.new(|cx| ChartView::new(request, state, cx));
            subs.push(cx.subscribe(&chart, |this, _, event, cx| match event {
                ChartEvent::Opened(Opened::Day(day)) => this.filter_to(day.clone(), cx),
                ChartEvent::Loaded { today } => {
                    if let Some(t) = today
                        && this.today.is_empty()
                    {
                        this.today = t.as_str().to_string();
                    }
                    // The chart's real height decides whether a short window folds it.
                    this.chart_loaded = true;
                    cx.notify();
                }
                ChartEvent::Opened(_) => {}
            }));
            chart
        });
        let search =
            cx.new(|cx| InputState::new(window, cx).placeholder("Search payee, bank text, memo…"));
        subs.push(
            cx.subscribe_in(&search, window, |this, input, ev: &InputEvent, _, cx| {
                if let InputEvent::Change = ev {
                    let q = input.read(cx).value().to_string();
                    this.search_changed(q, cx);
                }
            }),
        );
        let dates = [0, 1].map(|i| {
            let input = cx.new(|cx| InputState::new(window, cx).placeholder("YYYY-MM-DD"));
            subs.push(cx.subscribe_in(
                &input,
                window,
                move |this, input, ev: &InputEvent, _, cx| {
                    if let InputEvent::Change = ev {
                        let v = input.read(cx).value().trim().to_string();
                        this.date_changed(i, v, cx);
                    }
                },
            ));
            input
        });
        let mut this = AccountPage {
            route,
            state,
            focus: cx.focus_handle().tab_stop(true),
            scroll: UniformListScrollHandle::new(),
            top_scroll: gpui::ScrollHandle::new(),
            chart_box: gpui::ScrollHandle::new(),
            register_box: gpui::ScrollHandle::new(),
            chart_choice,
            chart_short: false,
            chart_drawn: false,
            chart_loaded: false,
            chart_height: None,
            chart_reported: None,
            top_focus: None,
            backend: None,
            today: String::new(),
            detail: None,
            detail_error: None,
            categories: Vec::new(),
            accounts: Vec::new(),
            names: Names::default(),
            candidates: Vec::new(),
            proposed: Vec::new(),
            ai_configured: false,
            connection: None,
            sync: Sync::Idle,
            review_count: 0,
            filters: Filters::default(),
            search,
            dates,
            search_timer: None,
            help_open: false,
            paged: Paged::default(),
            shared,
            type_focus: cx.focus_handle().tab_stop(true),
            load_started: Instant::now(),
            chart,
            day_filter: None,
            dates_pending: false,
            refocus: false,
            selected: 0,
            extra: Vec::new(),
            pending_reveal: None,
            seek: None,
            day_reveal: None,
            recent: HashMap::new(),
            glows: Glows::default(),
            glow_timer: None,
            live: Vec::new(),
            live_timer: None,
            visible: 0..0,
            bench: config.bench.map(|out| BenchRun {
                recorder: Recorder::default(),
                out,
                exit: config.exit_after_bench,
                seed: 0x5eed,
            }),
            menu: None,
            sheet: None,
            sheet_busy: false,
            sheet_error: None,
            sheet_focus: cx.focus_handle(),
            adding: None,
            picking: None,
            saved: None,
            error: None,
            corrected: HashMap::new(),
            ai_words: HashMap::new(),
            confirm: None,
            confirm_cancel: cx.focus_handle(),
            confirm_ok: cx.focus_handle(),
            split_cards: crate::pages::split_card::SplitCards::quiet(),
            cols: Default::default(),
            heads_compact: Default::default(),
            page_reads: 0,
            _subscriptions: subs,
        };
        this.maybe_start(cx);
        this
    }

    pub(crate) fn account_id(&self) -> Option<&str> {
        match &self.route {
            Route::Account { id, .. } if !id.is_empty() => Some(id),
            _ => None,
        }
    }

    pub(crate) fn name(&self) -> String {
        self.route.title()
    }

    pub(crate) fn currency(&self) -> String {
        self.detail
            .as_ref()
            .map(|d| d.currency().to_string())
            .unwrap_or_else(|| "USD".into())
    }

    pub(crate) fn account_path(&self) -> String {
        self.detail
            .as_ref()
            .map(|d| d.path.clone())
            .unwrap_or_default()
    }

    // ---- reads ----------------------------------------------------------------------------------

    /// Start once signed in (or on synthetic data): the account and its review count, the
    /// app's shared lists (read only on the first account page), and the register: the rows
    /// kept from the account's last visit, or its first page.
    fn maybe_start(&mut self, cx: &mut Context<Self>) {
        if self.backend.is_some() {
            return;
        }
        let (synthetic, rows, api) = {
            let s = self.state.read(cx);
            (s.config.synthetic, s.config.synthetic_rows, s.api.clone())
        };
        let Some(b) = backend(synthetic, rows, api, cx) else {
            return;
        };
        if b.is_synthetic() {
            self.today = synthetic::TODAY.into();
        }
        self.backend = Some(b.clone());
        let shared = self.shared.clone();
        shared.update(cx, |s, cx| s.start(&b, cx));
        self.take_lists(cx);
        self.read_account(cx);
        self.read_review_count(cx);
        let kept = self
            .account_id()
            .map(String::from)
            .and_then(|id| shared.update(cx, |s, _| s.take(&id)));
        match kept {
            Some(paged) => self.restore_register(paged, cx),
            None => self.reset_register(cx),
        }
    }

    fn get(
        &mut self,
        path: String,
        cx: &mut Context<Self>,
        done: impl FnOnce(&mut Self, Result<Value, Failure>, &mut Context<Self>) + 'static,
    ) {
        let Some(b) = self.backend.clone() else {
            return;
        };
        send(b, "GET", path, None, cx, done);
    }

    fn failed(&mut self, f: &Failure, cx: &mut Context<Self>) {
        // A revoked grant or a changed server identity is the app's to handle.
        if let Some(net) = &f.net {
            let net = net.clone();
            self.state.update(cx, |s, cx| s.request_failed(&net, cx));
        }
    }

    pub(crate) fn read_account(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.account_id().map(String::from) else {
            return;
        };
        self.get(format!("/accounts/{id}"), cx, |this, r, cx| {
            match r.and_then(|v| {
                serde_json::from_value::<AccountDetail>(v).map_err(|e| Failure {
                    words: e.to_string(),
                    net: None,
                })
            }) {
                Ok(d) => {
                    this.detail = Some(d);
                    this.detail_error = None;
                    this.find_connection(cx);
                }
                Err(f) => {
                    this.detail_error = Some(f.words.clone());
                    this.failed(&f, cx);
                }
            }
            cx.notify();
        });
    }

    /// The app's shared lists (names, proposed matches, whether AI categorization is set up,
    /// the ledger's today, the connections) as they now are.
    fn take_lists(&mut self, cx: &mut Context<Self>) {
        let s = self.shared.read(cx);
        if let Some(t) = &s.today {
            self.today = t.clone();
        }
        self.categories = s.categories.clone();
        self.accounts = s.accounts.clone();
        self.proposed = s.proposed.clone();
        self.ai_configured = s.ai_configured;
        self.rename();
        self.find_connection(cx);
        cx.notify();
    }

    /// After the person's own write: the proposed matches (a row's transfer card comes with
    /// its page).
    fn read_matching(&mut self, cx: &mut Context<Self>) {
        self.shared
            .update(cx, |s, cx| s.refresh(shared::List::Proposed, cx));
    }

    fn read_review_count(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.account_id().map(String::from) else {
            return;
        };
        self.get(
            crate::register::views::review_count_path(&id),
            cx,
            |this, r, cx| {
                if let Ok(v) = r {
                    this.review_count = v.get("total").and_then(Value::as_i64).unwrap_or(0);
                    cx.notify();
                }
            },
        );
    }

    /// The account's connection, from the shared list (Sync now).
    fn find_connection(&mut self, cx: &App) {
        let conn = self.detail.as_ref().and_then(|d| d.connection_id.clone());
        self.connection = conn.and_then(|id| {
            self.shared
                .read(cx)
                .connections
                .as_ref()?
                .iter()
                .find(|c| c.id == id)
                .cloned()
        });
    }

    fn rename(&mut self) {
        self.names = Names::new(
            self.categories
                .iter()
                .chain(self.accounts.iter())
                .map(|n| (n.path.as_str(), n.name.as_str())),
        );
    }

    /// New filters: read the register again from its first page.
    pub(crate) fn reset_register(&mut self, cx: &mut Context<Self>) {
        self.paged.reset();
        self.seek = None;
        self.live.clear();
        self.menu = None;
        self.picking = None;
        self.extra.clear();
        self.selected = 0;
        self.glows.clear();
        self.load_started = Instant::now();
        self.scroll.scroll_to_item(0, ScrollStrategy::Top);
        self.fetch_wanted(0..1, cx);
        cx.notify();
    }

    fn fetch_wanted(&mut self, visible: Range<usize>, cx: &mut Context<Self>) {
        let Some(id) = self.account_id().map(String::from) else {
            return;
        };
        for page in self.paged.wanted(visible) {
            let limit = self.paged.limit(page);
            self.paged.start(page);
            self.page_reads += 1;
            let generation = self.paged.generation();
            let path = self.filters.path(&id, &self.today, page * PAGE, limit);
            self.get(path, cx, move |this, r, cx| {
                let r = r.map_err(|f| {
                    this.failed(&f, cx);
                    f.words
                });
                let r =
                    r.and_then(|v| serde_json::from_value::<TxPage>(v).map_err(|e| e.to_string()));
                let ok = r.is_ok();
                let keep = this.pages_in_view();
                let first = this.paged.total().is_none();
                if this.paged.answer(generation, page, r, &keep).is_none() {
                    return;
                }
                if ok && first {
                    this.first_page(false, cx);
                }
                if ok {
                    this.seek_step(cx);
                }
                if !ok {
                    report::event(
                        cx,
                        "register_failed",
                        serde_json::json!({"error": this.paged.failure()}),
                    );
                }
                // More pages may be wanted now (the total is known, a read finished).
                let visible = this.visible.clone();
                this.fetch_wanted(visible, cx);
                cx.notify();
            });
        }
    }

    /// The register's first rows for these filters: its first answer, or (`kept`) the rows
    /// kept from the account's last visit.
    fn first_page(&mut self, kept: bool, cx: &mut Context<Self>) {
        let total = self.paged.len();
        let plain = self.filters == Filters::default();
        report::event(
            cx,
            if plain {
                "register_loaded"
            } else {
                "register_read"
            },
            serde_json::json!({"rows": total, "account": self.name(),
                "seconds": self.load_started.elapsed().as_secs_f64(),
                "source": if self.backend.as_ref().is_some_and(Backend::is_synthetic) { "synthetic" } else { "server" },
                "view": self.filters.status_key(), "filtered": !plain, "kept": kept}),
        );
        if let Some(id) = self.pending_reveal.take() {
            self.reveal_row(id, cx);
        }
        if kept {
            self.read_first_again(cx);
        } else {
            self.subscribe_live(cx);
        }
    }

    /// An account opened again (issue #33): show the rows kept from its last visit at once.
    fn restore_register(&mut self, paged: Paged, cx: &mut Context<Self>) {
        self.paged = paged;
        self.load_started = Instant::now();
        // The rows show at once; their `register_loaded` follows the shell's `page_shown`, as
        // a first read's does (the page is built inside the navigation that reports it), since
        // the desktop suite waits for the register after the page is shown.
        let this = cx.entity().downgrade();
        cx.defer(move |cx| {
            this.update(cx, |this, cx| this.first_page(true, cx)).ok();
        });
        cx.notify();
    }

    /// Read the kept register's first page again and glow what changed since the last visit;
    /// then subscribe to it, as a first answer does.
    fn read_first_again(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.account_id().map(String::from) else {
            return;
        };
        let generation = self.paged.generation();
        let path = self.filters.path(&id, &self.today, 0, PAGE);
        self.page_reads += 1;
        self.get(path, cx, move |this, r, cx| {
            if this.paged.generation() != generation {
                // New filters read their own first page meanwhile.
                return;
            }
            let r = r.map_err(|f| {
                this.failed(&f, cx);
                f.words
            });
            match r.and_then(|v| serde_json::from_value::<TxPage>(v).map_err(|e| e.to_string())) {
                Ok(answer) => {
                    let keep = this.pages_in_view();
                    if let Some(change) = this.paged.answer(generation, 0, Ok(answer), &keep) {
                        report::event(
                            cx,
                            "register_refreshed",
                            serde_json::json!({"rows": this.paged.len(),
                                "seconds": this.load_started.elapsed().as_secs_f64(),
                                "added": change.added.len(), "changed": change.changed.len(),
                                "removed": change.removed.len()}),
                        );
                        this.merged(change, true, cx);
                    }
                }
                // The kept rows stay; the live subscription reads the page again.
                Err(e) => report::event(cx, "register_failed", serde_json::json!({"error": e})),
            }
            this.subscribe_live(cx);
            let visible = this.visible.clone();
            this.fetch_wanted(visible, cx);
            cx.notify();
        });
    }

    /// The page closes: keep its register for the account's next visit, when it shows what a
    /// visit opens with (no filter).
    fn keep_register(&mut self, cx: &mut App) {
        let (Some(id), Some(b)) = (self.account_id().map(String::from), self.backend.clone())
        else {
            return;
        };
        if self.filters != Filters::default() {
            return;
        }
        if let Some(kept) = self.paged.kept() {
            self.shared.update(cx, |s, _| s.keep(&b, id, kept));
        }
    }

    fn pages_in_view(&self) -> HashSet<usize> {
        if self.visible.is_empty() {
            return HashSet::from([0]);
        }
        let first = Paged::page_of(self.visible.start);
        let last = Paged::page_of(self.visible.end - 1);
        (first..=last).chain([0]).collect()
    }

    /// The list drew these rows: read their pages, and subscribe to them once the scroll rests.
    pub(crate) fn rows_shown(&mut self, range: Range<usize>, cx: &mut Context<Self>) {
        if range == self.visible {
            return;
        }
        let pages_before = self.pages_in_view();
        self.visible = range.clone();
        self.paged.touch(range.clone());
        self.fetch_wanted(range, cx);
        if self.pages_in_view() != pages_before && self.paged.total().is_some() {
            self.live_timer = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(LIVE_SETTLE).await;
                this.update(cx, |this, cx| this.subscribe_live(cx)).ok();
            }));
        }
    }

    // ---- live updates ---------------------------------------------------------------------------

    /// Subscribe to the first page and the pages in view (L46); drop the others.
    fn subscribe_live(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.account_id().map(String::from) else {
            return;
        };
        if self.backend.as_ref().is_some_and(Backend::is_synthetic) {
            return;
        }
        let mut wanted: Vec<usize> = vec![0];
        let mut in_view: Vec<usize> = self
            .pages_in_view()
            .into_iter()
            .filter(|p| *p != 0)
            .collect();
        in_view.sort_unstable();
        wanted.extend(in_view.into_iter().take(LIVE_PAGES));
        self.live.retain(|(p, _)| wanted.contains(p));
        for page in wanted {
            if self.live.iter().any(|(p, _)| *p == page) {
                continue;
            }
            let pairs = self.filters.query(&id, &self.today, page * PAGE, PAGE);
            let refs: Vec<(&str, &str)> = pairs
                .iter()
                .map(|(k, v)| (k.as_str(), v.as_str()))
                .collect();
            let sub = live::subscribe(
                cx,
                "register",
                "/transactions",
                live::protocol::query(&refs),
            );
            self.live.push((page, sub));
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
                let Some(page) = self
                    .live
                    .iter()
                    .find(|(_, s)| s.id() == id)
                    .map(|(p, _)| *p)
                else {
                    return;
                };
                if *status != 200 {
                    report::event(
                        cx,
                        "register_live_failed",
                        serde_json::json!({"status": status}),
                    );
                    return;
                }
                let Ok(answer) = serde_json::from_value::<TxPage>((**body).clone()) else {
                    return;
                };
                let keep = self.pages_in_view();
                let generation = self.paged.generation();
                let Some(change) = self.paged.answer(generation, page, Ok(answer), &keep) else {
                    return;
                };
                self.merged(change, !first, cx);
            }
            LiveEvent::Changed(c) if !self.live.is_empty() => {
                self.glows.notice(c, Instant::now());
                // A notice no update follows glows its named rows on its own after a second.
                self.glow_timer = Some(cx.spawn(async move |this, cx| {
                    cx.background_executor()
                        .timer(live::glow::NOTICE_WAIT)
                        .await;
                    this.update(cx, |this, cx| this.settle_notices(cx)).ok();
                }));
            }
            _ => {}
        }
    }

    /// A page's answer was merged: glow what changed (not on the first answer after
    /// subscribing, which only catches up).
    fn merged(
        &mut self,
        change: crate::register::window::Change,
        glow: bool,
        cx: &mut Context<Self>,
    ) {
        let now = Instant::now();
        self.recent
            .retain(|_, (_, at)| now.duration_since(*at) < Duration::from_secs(60));
        let names = self.names.clone();
        let core = |t: &Tx| t.row(&shown_name(t, &names));
        let mut merge = live::glow::Merge {
            added: change.added.clone(),
            removed: change.removed.clone(),
            ..Default::default()
        };
        for (old, new) in &change.changed {
            let prev = live::glow::Previous::between(&core(old), &core(new)).unwrap_or_default();
            self.recent.insert(new.id.clone(), (prev.clone(), now));
            merge.changed.push((new.id.clone(), prev));
        }
        if change.is_noop() && !(glow && self.glows.has_pending_notices()) {
            if change.shifted {
                cx.notify();
            }
            return;
        }
        let held: HashSet<String> = self.paged.held().map(|t| t.id.clone()).collect();
        let lit = if glow {
            self.glows.merged(&merge, &|id| held.contains(id), now)
        } else {
            Vec::new()
        };
        self.selected = self.selected.min(self.paged.len().saturating_sub(1));
        report::event(
            cx,
            "register_live",
            serde_json::json!({"added": change.added.len(), "changed": change.changed.len(),
                "removed": change.removed.len(), "rows": self.paged.len(), "glowing": lit,
                "caught_up": !glow, "by_agent": self.agent_glows(&lit)}),
        );
        if glow {
            // A change may move balances, counts and the review count.
            self.read_account(cx);
            self.read_review_count(cx);
        }
        self.glow_started(cx);
        cx.notify();
    }

    fn settle_notices(&mut self, cx: &mut Context<Self>) {
        let held: HashSet<String> = self.paged.held().map(|t| t.id.clone()).collect();
        let lit = self.glows.settle(&|id| held.contains(id), Instant::now());
        if !lit.is_empty() {
            report::event(
                cx,
                "register_live",
                serde_json::json!({"added": 0, "changed": 0, "removed": 0, "rows": self.paged.len(),
                    "glowing": lit, "caught_up": false, "by_agent": self.agent_glows(&lit),
                    "notice_only": true}),
            );
            self.glow_started(cx);
            cx.notify();
        }
    }

    fn agent_glows(&self, ids: &[String]) -> Vec<String> {
        let now = Instant::now();
        ids.iter()
            .filter(|id| self.glows.get(id, now).is_some_and(|(g, _)| g.by_agent))
            .cloned()
            .collect()
    }

    /// With reduced motion the tint is steady: redraw once when the glow ends. Otherwise the
    /// list asks for frames while a glow fades.
    fn glow_started(&mut self, cx: &mut Context<Self>) {
        self.glow_timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(live::glow::GLOW + Duration::from_millis(50))
                .await;
            this.update(cx, |this, cx| {
                this.glows.prune(Instant::now());
                cx.notify();
            })
            .ok();
        }));
    }

    // ---- filters ----------------------------------------------------------------------------------

    pub(crate) fn choose_view(&mut self, view: View, shown: Shown, cx: &mut Context<Self>) {
        if self.filters.view == view && self.filters.shown == shown {
            return;
        }
        self.filters.view = view;
        self.filters.shown = if view == View::All { shown } else { Shown::All };
        self.filters_changed(cx);
    }

    pub(crate) fn filters_changed(&mut self, cx: &mut Context<Self>) {
        self.saved = None;
        report::event(
            cx,
            "register_filters",
            serde_json::json!({"view": self.filters.status_key(), "q": self.filters.q,
                "start": self.filters.start, "end": self.filters.end,
                "needs_review": self.filters.review_only, "include_voided": self.filters.show_voided}),
        );
        self.reset_register(cx);
    }

    fn search_changed(&mut self, q: String, cx: &mut Context<Self>) {
        if q == self.filters.q {
            return;
        }
        self.search_timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SEARCH_DEBOUNCE).await;
            this.update(cx, |this, cx| {
                this.filters.q = q;
                this.filters_changed(cx);
            })
            .ok();
        }));
    }

    /// A typed date: used once it is a whole day (or empty).
    fn date_changed(&mut self, which: usize, v: String, cx: &mut Context<Self>) {
        if !crate::register::views::valid_day(&v) {
            cx.notify();
            return;
        }
        let slot = if which == 0 {
            &mut self.filters.start
        } else {
            &mut self.filters.end
        };
        if *slot == v {
            return;
        }
        *slot = v;
        self.day_filter = None;
        self.filters_changed(cx);
    }

    pub(crate) fn set_dates(
        &mut self,
        start: &str,
        end: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for (input, v) in self.dates.clone().iter().zip([start, end]) {
            input.update(cx, |s, cx| s.set_value(v.to_string(), window, cx));
        }
    }

    /// Filter the register to one day (a chart day was opened): a day ahead in Upcoming, where
    /// its plans are, as on the web.
    fn filter_to(&mut self, day: Day, cx: &mut Context<Self>) {
        let d = day.as_str().to_string();
        let ahead = !self.today.is_empty() && d.as_str() > self.today.as_str();
        if ahead {
            self.filters.view = View::Upcoming;
        } else if self.filters.view == View::Upcoming {
            self.filters.view = View::All;
        }
        self.filters.start = d.clone();
        self.filters.end = d.clone();
        self.day_filter = Some(day);
        report::event(cx, "register_filtered", serde_json::json!({"day": d}));
        self.dates_pending = true;
        self.filters_changed(cx);
    }

    pub(crate) fn clear_day(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.day_filter.take().is_some() {
            self.filters.start.clear();
            self.filters.end.clear();
            self.set_dates("", "", window, cx);
            report::event(cx, "register_filtered", serde_json::json!({"day": null}));
            self.filters_changed(cx);
        }
    }

    // ---- selection ------------------------------------------------------------------------------

    pub(crate) fn select(&mut self, ix: usize, cx: &mut Context<Self>) {
        let n = self.paged.len();
        if n == 0 {
            return;
        }
        self.extra.clear();
        self.selected = ix.min(n - 1);
        self.split_cards.moved();
        self.scroll
            .scroll_to_item(self.selected, ScrollStrategy::Nearest);
        cx.notify();
    }

    // ---- the chart's fold (#50, L55) --------------------------------------------------------------

    /// Whether the chart shows: the person's choice; until they make one, a window too short for
    /// it and eight register rows folds it.
    pub fn chart_shown(&self) -> bool {
        self.chart.is_some() && self.chart_choice.unwrap_or(!self.chart_short)
    }

    /// Show chart / Hide chart, and `g`: the person's choice, remembered between runs.
    pub(crate) fn toggle_chart(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(chart) = &self.chart else {
            return;
        };
        let show = !self.chart_shown();
        // A folded chart cannot keep the focus: the register takes it.
        if !show && chart.focus_handle(cx).contains_focused(window, cx) {
            window.focus(&self.focus, cx);
        }
        self.chart_choice = Some(show);
        if show {
            // Shown, it comes into view even where the parts above the register scroll.
            self.top_scroll
                .scroll_to_item(self.top_part(TopPart::Chart));
        }
        if let Some(dir) = &self.state.read(cx).config.config_dir
            && let Err(e) = crate::register::layout::save_chart_choice(dir, show)
        {
            log::warn!("could not remember whether the chart shows: {e}");
        }
        cx.notify();
    }

    /// Fold the chart in a window too short for it and eight register rows, and bring it back
    /// when the window grows (only until the person chooses, and not while the Add form or the
    /// search help takes room for a while). Reads where the chart and the register were drawn
    /// last frame.
    pub(crate) fn fit_chart(&mut self, window: &Window, cx: &mut Context<Self>) {
        let drawn = self.chart_box.bounds().size.height.as_f32();
        if self.chart_drawn && self.chart_loaded && drawn > 0.0 {
            self.chart_height = Some(drawn);
        }
        if self.chart.is_none()
            || self.chart_choice.is_some()
            || self.adding.is_some()
            || self.help_open
        {
            return;
        }
        let register = self.register_box.bounds().size.height.as_f32();
        if register <= 0.0 {
            return;
        }
        let window_height = window.viewport_size().height.as_f32();
        let full = self
            .chart_height
            .unwrap_or_else(|| crate::register::layout::chart_estimate(window_height));
        // The gap between the chart and its neighbours (`gap_3`, in rems).
        let gap = window.rem_size().as_f32() * 0.75;
        let now = if self.chart_drawn { drawn + gap } else { 0.0 };
        let rows = (register - REGISTER_CHROME + now - (full + gap)) / ROW_HEIGHT;
        let short = crate::register::layout::too_short(rows, self.chart_short);
        if short != self.chart_short {
            self.chart_short = short;
            // The next frame measures the layout this one draws.
            cx.notify();
        }
    }

    /// Say in the report when the chart folds or unfolds, and why.
    pub(crate) fn report_chart(&mut self, cx: &mut Context<Self>) {
        if self.chart.is_none() {
            return;
        }
        let shown = self.chart_shown();
        if self.chart_reported != Some(shown) {
            self.chart_reported = Some(shown);
            report::event(
                cx,
                "chart_shown",
                serde_json::json!({
                    "shown": shown,
                    "chosen": self.chart_choice.is_some(),
                    "short_window": self.chart_short,
                }),
            );
        }
    }

    /// A part's item in the region above the register: the header and band, the chart while
    /// it shows, then the tabs, the filters and what opens under them.
    pub(crate) fn top_part(&self, part: TopPart) -> usize {
        match part {
            TopPart::Chart => 1,
            TopPart::Controls => 1 + usize::from(self.chart_shown()),
        }
    }

    /// In a window too short for the parts above the register, bring the tabs and the filters
    /// (the search field) into view.
    pub(crate) fn show_controls(&self) {
        self.top_scroll
            .scroll_to_item(self.top_part(TopPart::Controls));
    }

    /// A part above the register that has just taken the focus (Tab, a screen reader, the
    /// chart's keys) comes into view, where those parts scroll (a window too short for them).
    pub(crate) fn follow_focus(&mut self, window: &Window, cx: &App) {
        let has = |h: FocusHandle| h.contains_focused(window, cx);
        let part = if self
            .chart
            .as_ref()
            .is_some_and(|c| self.chart_shown() && has(c.focus_handle(cx)))
        {
            Some(TopPart::Chart)
        } else if has(self.search.focus_handle(cx))
            || self.dates.iter().any(|d| has(d.focus_handle(cx)))
        {
            Some(TopPart::Controls)
        } else {
            None
        };
        if part != self.top_focus {
            self.top_focus = part;
            if let Some(p) = part {
                self.top_scroll.scroll_to_item(self.top_part(p));
            }
        }
    }

    pub(crate) fn page_rows(&self) -> usize {
        self.scroll
            .0
            .borrow()
            .base_handle
            .bounds()
            .size
            .height
            .to_f64()
            .div_euclid(f64::from(ROW_HEIGHT))
            .max(1.0) as usize
    }

    /// Previous / Next: a page (200 rows) up or down, as the web's paging.
    pub(crate) fn page_step(&mut self, forward: bool, cx: &mut Context<Self>) {
        let start = Paged::page_of(self.selected) * PAGE;
        let ix = if forward {
            start + PAGE
        } else {
            start.saturating_sub(PAGE)
        };
        if ix >= self.paged.len() {
            return;
        }
        self.select(ix, cx);
        self.scroll.scroll_to_item(ix, ScrollStrategy::Top);
    }

    pub(crate) fn extend(&mut self, down: bool, cx: &mut Context<Self>) {
        let n = self.paged.len();
        if n == 0 {
            return;
        }
        let next = if down {
            (self.selected + 1).min(n - 1)
        } else {
            self.selected.saturating_sub(1)
        };
        for ix in [self.selected, next] {
            if !self.extra.contains(&ix) && self.extra.len() < api::MAX_ANCHORS {
                self.extra.push(ix);
            }
        }
        self.selected = next;
        self.scroll.scroll_to_item(next, ScrollStrategy::Nearest);
        report::event(
            cx,
            "rows_selected",
            serde_json::json!({"count": self.extra.len()}),
        );
        cx.notify();
    }

    pub(crate) fn toggle_row(&mut self, ix: usize, cx: &mut Context<Self>) {
        if self.extra.is_empty() && ix != self.selected {
            self.extra.push(self.selected);
        }
        if let Some(pos) = self.extra.iter().position(|&x| x == ix) {
            self.extra.remove(pos);
        } else if self.extra.len() < api::MAX_ANCHORS {
            self.extra.push(ix);
        }
        self.selected = ix;
        report::event(
            cx,
            "rows_selected",
            serde_json::json!({"count": self.extra.len()}),
        );
        cx.notify();
    }

    /// Select row `id` once the register's first page is held: where it is held, else found by
    /// its position ([`locate`]), else on its day. `how` in `row_revealed` says which.
    fn reveal_row(&mut self, id: String, cx: &mut Context<Self>) {
        if self.select_id(&id, cx) {
            let how = if self.day_reveal.take().as_deref() == Some(id.as_str()) {
                "day"
            } else {
                "held"
            };
            report::event(
                cx,
                "row_revealed",
                serde_json::json!({"id": id, "row": self.selected, "how": how}),
            );
            return;
        }
        if self.day_reveal.take().is_some() {
            report::event(cx, "row_not_found", serde_json::json!({"id": id}));
            return;
        }
        self.locate(id, cx);
    }

    /// Find a row past the held pages: its day, then how many rows come before that day.
    fn locate(&mut self, id: String, cx: &mut Context<Self>) {
        let Some(account) = self.account_id().map(String::from) else {
            return;
        };
        let path =
            crate::bills::with_query(&format!("/transactions/{id}"), &[("account", &account)]);
        self.get(path, cx, move |this, r, cx| {
            // Only a row with a leg on this account is in its register.
            let mine = |v: &Value| {
                let path = this.account_path();
                let on = |k: &str| {
                    v.get(k)
                        .and_then(Value::as_str)
                        .is_some_and(|p| !path.is_empty() && p == path)
                };
                on("account_path")
                    || on("transfer_account_path")
                    || on("split_account_path")
                    || v.get("postings")
                        .and_then(Value::as_array)
                        .is_some_and(|ps| {
                            ps.iter().any(|p| {
                                p.get("account_id").and_then(Value::as_str)
                                    == Some(account.as_str())
                            })
                        })
            };
            let day = r
                .ok()
                .filter(|v| mine(v))
                .and_then(|v| v.get("date").and_then(Value::as_str).map(String::from));
            let Some(path) = day
                .as_deref()
                .and_then(|d| locate::newer_rows_path(&this.filters, &account, &this.today, d))
            else {
                report::event(cx, "row_not_found", serde_json::json!({"id": id}));
                return;
            };
            let day = day.unwrap_or_default();
            this.get(path, cx, move |this, r, cx| {
                let newer = r
                    .ok()
                    .and_then(|v| v.get("total").and_then(Value::as_u64))
                    .map(|n| n as usize);
                match newer {
                    Some(offset) if offset < this.paged.len() => {
                        this.seek = Some(Seek::new(id, day, offset));
                        this.seek_to(offset, cx);
                        this.seek_step(cx);
                    }
                    _ => this.reveal_on_day(id, day, cx),
                }
            });
        });
    }

    /// Scroll the register to `ix` so its page is read.
    fn seek_to(&mut self, ix: usize, cx: &mut Context<Self>) {
        self.selected = ix.min(self.paged.len().saturating_sub(1));
        self.scroll
            .scroll_to_item(self.selected, ScrollStrategy::Top);
        self.fetch_wanted(ix..ix + 1, cx);
        cx.notify();
    }

    /// A page arrived: go on with a seek under way.
    fn seek_step(&mut self, cx: &mut Context<Self>) {
        let Some(mut seek) = self.seek.take() else {
            return;
        };
        match seek.step(&self.paged) {
            Step::Found(ix) => {
                self.select(ix, cx);
                self.scroll.scroll_to_item(ix, ScrollStrategy::Center);
                report::event(
                    cx,
                    "row_revealed",
                    serde_json::json!({"id": seek.id, "row": ix, "how": "position"}),
                );
            }
            Step::Next(ix) => {
                self.seek = Some(seek);
                self.seek_to(ix, cx);
            }
            Step::Wait => self.seek = Some(seek),
            Step::Fallback => self.reveal_on_day(seek.id, seek.day, cx),
        }
    }

    /// Show the row's day alone (as a chart day does) and select the row there.
    fn reveal_on_day(&mut self, id: String, day: String, cx: &mut Context<Self>) {
        let Some(d) = Day::parse(&day) else {
            report::event(cx, "row_not_found", serde_json::json!({"id": id}));
            return;
        };
        self.day_reveal = Some(id.clone());
        self.pending_reveal = Some(id);
        self.filter_to(d, cx);
    }

    fn select_id(&mut self, id: &str, cx: &mut Context<Self>) -> bool {
        match self.paged.position(id) {
            Some(ix) => {
                self.select(ix, cx);
                true
            }
            None => false,
        }
    }

    // ---- rows -----------------------------------------------------------------------------------

    pub(crate) fn row_view(&self, t: &Tx) -> RowView {
        let path = self.account_path();
        let currency = self.currency();
        let detail = self.detail.as_ref();
        rows::view(
            t,
            &rows::Context {
                account_path: &path,
                currency: &currency,
                names: Some(&self.names),
                candidates: &self.candidates,
                proposed: &self.proposed,
                ai_configured: self.ai_configured,
                brokerage_feed: detail.is_some_and(|d| {
                    d.account_type == "brokerage" && d.holdings_source.as_deref() == Some("feed")
                }),
                no_feed: detail.is_some_and(|d| d.connection_id.is_none()),
            },
        )
    }

    pub(crate) fn tx(&self, id: &str) -> Option<Tx> {
        self.paged.held().find(|t| t.id == id).cloned()
    }

    fn row_anchor(&self, ix: usize) -> Option<Anchor> {
        let t = self.paged.get(ix)?;
        let core = t.row(&self.row_view(t).name);
        let mut a = Anchor::transaction(&core, self.account_id());
        if let crate::agent::api::ApiAnchor::Transaction { filters, .. } = &mut a.api {
            *filters = Some(
                self.filters
                    .agent_filters(&self.today, Paged::page_of(ix) * PAGE),
            );
        }
        a.label = core.anchor_label_in(&self.currency());
        if let crate::agent::api::ApiAnchor::Transaction { label, .. } = &mut a.api {
            *label = Some(a.label.clone());
        }
        Some(a)
    }

    /// Enter on a row: its menu (or the pick-mode question).
    pub(crate) fn open_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(kind) = agent_panel::take_pick(cx) {
            let anchors = self.row_anchor(self.selected).into_iter().collect();
            agent_panel::ask(kind, anchors, window, cx);
            return;
        }
        if let Some(a) = self.row_anchor(self.selected) {
            report::event(
                cx,
                "item_opened",
                serde_json::json!({"page": "account", "item": a.label}),
            );
            self.open_menu(self.selected, window, cx);
        }
    }

    pub(crate) fn open_menu(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(t) = self.paged.get(ix).cloned() else {
            return;
        };
        let v = self.row_view(&t);
        let mut items = vec![MenuItem::Ask, MenuItem::Change, MenuItem::History];
        if matches!(v.cell, rows::Cell::Picker { .. }) && !v.dimmed {
            items.push(MenuItem::Category);
        }
        items.extend(v.actions.iter().map(|a| MenuItem::Act(*a)));
        self.selected = ix;
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        self.menu = Some(Menu {
            ix,
            items,
            selected: 0,
            focus,
        });
        report::event(cx, "row_menu", serde_json::json!({"open": true, "row": ix}));
        cx.notify();
    }

    pub(crate) fn close_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.menu.take().is_some() {
            window.focus(&self.focus, cx);
            report::event(cx, "row_menu", serde_json::json!({"open": false}));
            cx.notify();
        }
    }

    pub(crate) fn choose(&mut self, item: MenuItem, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ix) = self.menu.as_ref().map(|m| m.ix) else {
            return;
        };
        self.close_menu(window, cx);
        let Some(t) = self.paged.get(ix).cloned() else {
            return;
        };
        report::event(
            cx,
            "row_action",
            serde_json::json!({"item": format!("{item:?}"), "id": t.id}),
        );
        match item {
            MenuItem::Ask | MenuItem::Change => {
                let kind = if item == MenuItem::Ask {
                    AskKind::Ask
                } else {
                    AskKind::Change
                };
                let anchors = self.row_anchor(ix).into_iter().collect();
                agent_panel::ask(kind, anchors, window, cx);
            }
            MenuItem::History => self.open_history(&t, cx),
            MenuItem::Category => self.open_picker(&t, window, cx),
            MenuItem::Act(a) => self.act(&t, a, window, cx),
        }
    }

    /// A row action: a form in the side sheet, a question first, or the write at once.
    pub(crate) fn act(&mut self, t: &Tx, a: Action, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(q) = a.confirm() {
            self.confirm = Some((t.id.clone(), a, q));
            window.focus(&self.confirm_cancel, cx);
            cx.notify();
            return;
        }
        match a {
            Action::FindTransferPair => self.find_pairs(t, window, cx),
            Action::Memo => {
                let memo = t.memo.clone().unwrap_or_default();
                let input = cx.new(|cx| {
                    let mut s = InputState::new(window, cx).placeholder("Your note on this row");
                    s.set_value(memo, window, cx);
                    s
                });
                self.open_sheet(t, Sheet::Memo { input }, window, cx);
            }
            // The schedule a row belongs to, in its form on Bills & income (purser#1485).
            Action::OpenSchedule => {
                if let Some(s) = &t.schedule {
                    crate::shell::navigate(Route::EditSchedule { id: s.id.clone() }, window, cx);
                }
            }
            // The recommended split's card on Needs attention, where it is accepted, edited or
            // declined (purser#1486; its panel in the register is out of the beta, L48, L62).
            Action::RecommendedSplit => {
                crate::shell::navigate(
                    Route::NeedsAttention {
                        type_key: Some("split".into()),
                    },
                    window,
                    cx,
                );
            }
            Action::Edit => {
                let d = EditDraft::of(t);
                let inputs = [d.date, d.payee, d.memo, d.amount].map(|v| {
                    cx.new(|cx| {
                        let mut s = InputState::new(window, cx);
                        s.set_value(v, window, cx);
                        s
                    })
                });
                self.open_sheet(t, Sheet::Edit { inputs }, window, cx);
            }
            Action::Override => {
                let inputs = [forms::edit_text(t.amount.as_deref()), t.date.clone()].map(|v| {
                    cx.new(|cx| {
                        let mut s = InputState::new(window, cx);
                        s.set_value(v, window, cx);
                        s
                    })
                });
                self.open_sheet(t, Sheet::Override { inputs }, window, cx);
            }
            Action::Void => {
                let reason = crate::pages::bills::widgets::Choice::new(
                    crate::pages::bills::widgets::Opt::list(&forms::VOID_REASONS),
                    "duplicate",
                    false,
                    window,
                    cx,
                    |this: &mut Self, v, _, cx| {
                        if let Some((_, Sheet::Void { draft, .. })) = &mut this.sheet {
                            draft.reason = v;
                        }
                        cx.notify();
                    },
                );
                let duplicate = crate::pages::bills::widgets::Choice::new(
                    Vec::new(),
                    "",
                    false,
                    window,
                    cx,
                    |this: &mut Self, v, _, cx| {
                        if let Some((_, Sheet::Void { draft, .. })) = &mut this.sheet {
                            draft.duplicate_of = v;
                        }
                        cx.notify();
                    },
                );
                let note = cx.new(|cx| InputState::new(window, cx));
                self.open_sheet(
                    t,
                    Sheet::Void {
                        draft: VoidDraft::new(),
                        reason,
                        duplicate,
                        note,
                        candidates: None,
                    },
                    window,
                    cx,
                );
                let path = forms::void_candidates_path(t, &self.account_path());
                let tx = t.clone();
                self.get(path, cx, move |this, r, cx| {
                    let rows: Vec<Tx> = r.ok().map(|v| list(&v)).unwrap_or_default();
                    if let Some((id, Sheet::Void { candidates, .. })) = &mut this.sheet
                        && *id == tx.id
                    {
                        *candidates = Some(forms::void_candidates(&tx, rows));
                    }
                    cx.notify();
                });
            }
            Action::MarkPaid | Action::FindTransfer => {
                let transfer = a == Action::FindTransfer;
                let no_feed = self
                    .detail
                    .as_ref()
                    .is_some_and(|d| d.connection_id.is_none());
                self.open_sheet(
                    t,
                    Sheet::MarkPaid {
                        candidates: (no_feed && !transfer).then(Vec::new),
                        picked: 0,
                        transfer,
                    },
                    window,
                    cx,
                );
                if !no_feed || transfer {
                    let path = paid_candidates_path(t, &self.account_path());
                    let id = t.id.clone();
                    self.get(path, cx, move |this, r, cx| {
                        let rows: Vec<Tx> = r.ok().map(|v| list(&v)).unwrap_or_default();
                        if let Some((sid, Sheet::MarkPaid { candidates, .. })) = &mut this.sheet
                            && *sid == id
                        {
                            *candidates = Some(rows.into_iter().filter(|r| r.id != id).collect());
                        }
                        cx.notify();
                    });
                }
            }
            Action::Split => {
                let draft = SplitDraft::of(t);
                self.open_split(t, draft, window, cx);
                if t.split_lines > 0 {
                    let tx = t.clone();
                    self.get(format!("/transactions/{}", t.id), cx, move |this, r, cx| {
                        if let Ok(v) = r
                            && let Some((_, Sheet::Split { editor })) = &this.sheet
                        {
                            let draft = SplitDraft::from_detail(&tx, &v);
                            editor.update(cx, |e, cx| e.set_draft(draft, cx));
                        }
                    });
                }
            }
            Action::ConfirmCategory => {
                let value = rows::category_value(t);
                self.write(
                    forms::category_request(t, &value, &self.account_path()),
                    t.id.clone(),
                    cx,
                );
            }
            Action::RecategorizeWithAi => self.ask_ai(t, cx),
            other => {
                if let Some(w) = forms::action_request(t, other) {
                    self.write(w, t.id.clone(), cx);
                }
            }
        }
    }

    pub(crate) fn decide(
        &mut self,
        t: &Tx,
        d: Decision,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        report::event(
            cx,
            "row_decision",
            serde_json::json!({"decision": d.key(), "id": t.id}),
        );
        let candidate = rows::row_candidate(t, &self.candidates).cloned();
        let matched = self.proposed.iter().find(|m| m.posted_id == t.id).cloned();
        match d {
            Decision::LinkTransfer => {
                self.open_sheet(t, Sheet::LinkTransfer { auto: false }, window, cx)
            }
            Decision::NotATransfer => {
                let Some(c) = candidate else { return };
                self.not_a_transfer(t, &c, cx);
            }
            Decision::Match | Decision::NotThisOne => {
                let Some(m) = matched else { return };
                let verb = if d == Decision::Match {
                    "confirm"
                } else {
                    "reject"
                };
                self.write(
                    Write::post(format!("/matching/{}/{verb}", m.id), None),
                    t.id.clone(),
                    cx,
                );
            }
            Decision::Accept => {
                let note = cx.new(|cx| {
                    InputState::new(window, cx).placeholder("Why it is right (optional)")
                });
                self.open_sheet(t, Sheet::Accept { note }, window, cx);
            }
            Decision::SendToAi => self.ask_ai(t, cx),
        }
    }

    /// "Not a transfer" on a pair: its card's decision when it has one, else the pair's
    /// rejection; a pair a save answered is no longer shown.
    pub(crate) fn not_a_transfer(&mut self, t: &Tx, c: &TransferCandidate, cx: &mut Context<Self>) {
        let w = match &c.suggestion_id {
            Some(s) => Write::post(
                format!("/suggestions/{s}/decide"),
                Some(serde_json::json!({"decision": "reject", "reject_scope": "exact"})),
            ),
            None => Write::post(
                "/matching/transfer-candidates/reject",
                Some(
                    serde_json::json!({"outgoing_id": c.outgoing_id, "incoming_id": c.incoming_id}),
                ),
            ),
        };
        self.forget_pair(c);
        self.write(w, t.id.clone(), cx);
    }

    /// A pair decided: it is not the row's recommendation any more.
    fn forget_pair(&mut self, c: &TransferCandidate) {
        self.candidates
            .retain(|o| !(o.outgoing_id == c.outgoing_id && o.incoming_id == c.incoming_id));
    }

    /// Find transfer…: the row's pairs over its whole history (`?transaction=`, purser#1491),
    /// read only now, in the side sheet.
    fn find_pairs(&mut self, t: &Tx, window: &mut Window, cx: &mut Context<Self>) {
        self.open_sheet(t, Sheet::FindPairs { found: None }, window, cx);
        let id = t.id.clone();
        let path = crate::bills::with_query(
            "/matching/transfer-candidates",
            &[("transaction", id.as_str())],
        );
        self.get(path, cx, move |this, r, cx| {
            if let Some((sid, Sheet::FindPairs { found })) = &mut this.sheet
                && *sid == id
            {
                *found = Some(r.map(|v| list(&v)).map_err(|f| f.words));
            }
            cx.notify();
        });
    }

    /// A pair Find transfer… found: link it (the Link transfer sheet, as on the row's card) or
    /// say it is not a transfer.
    pub(crate) fn found_pair(
        &mut self,
        id: &str,
        pair: usize,
        link: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(c) = (match &self.sheet {
            Some((_, Sheet::FindPairs { found: Some(Ok(f)) })) => f.get(pair).cloned(),
            _ => None,
        }) else {
            return;
        };
        let Some(t) = self.tx(id) else { return };
        report::event(
            cx,
            "row_decision",
            serde_json::json!({"decision": if link { "link-found" } else { "not-transfer-found" }, "id": id}),
        );
        if link {
            self.forget_pair(&c);
            self.candidates.push(c);
            self.open_sheet(&t, Sheet::LinkTransfer { auto: false }, window, cx);
        } else {
            self.close_sheet(window, cx);
            self.not_a_transfer(&t, &c, cx);
        }
    }

    fn ask_ai(&mut self, t: &Tx, cx: &mut Context<Self>) {
        let Some(b) = self.backend.clone() else {
            return;
        };
        let w = forms::ask_ai_request(&t.id);
        let (id, credit, before) = (t.id.clone(), t.credit(), rows::category_value(t));
        let posted = t.status == "posted";
        self.ai_words.insert(id.clone(), "Asking the AI…".into());
        cx.notify();
        send(b, w.method, w.path, w.body, cx, move |this, r, cx| {
            match r {
                Ok(v) => {
                    let result = v.pointer("/results/0").cloned().unwrap_or(Value::Null);
                    let words = forms::ask_result_words(&result, &this.names, credit);
                    if posted && result.get("outcome").and_then(Value::as_str) == Some("changed") {
                        this.corrected.insert(id.clone(), before);
                    }
                    this.ai_words.insert(id.clone(), words);
                    this.refresh(cx);
                }
                Err(f) => {
                    this.ai_words.remove(&id);
                    this.error = Some(f.words.clone());
                    this.failed(&f, cx);
                }
            }
            cx.notify();
        });
    }

    /// A category chosen in a row's picker. A posted row is corrected by a reversal and a
    /// replacement, which then offers "Changed from X · Undo".
    pub(crate) fn choose_category(&mut self, id: &str, value: String, cx: &mut Context<Self>) {
        self.picking = None;
        let Some(t) = self.tx(id) else { return };
        let before = rows::category_value(&t);
        if value == before {
            cx.notify();
            return;
        }
        if t.status == "posted" {
            self.corrected.insert(t.id.clone(), before);
        }
        report::event(
            cx,
            "row_category",
            serde_json::json!({"id": id, "category": value}),
        );
        let w = forms::category_request(&t, &value, &self.account_path());
        self.write(w, t.id.clone(), cx);
    }

    /// "Changed from X · Undo": the previous category back, through the same write.
    pub(crate) fn undo_correction(&mut self, id: &str, cx: &mut Context<Self>) {
        let (Some(t), Some(previous)) = (self.tx(id), self.corrected.remove(id)) else {
            return;
        };
        let w = forms::category_request(&t, &previous, &self.account_path());
        self.write(w, t.id.clone(), cx);
    }

    fn open_picker(&mut self, t: &Tx, window: &mut Window, cx: &mut Context<Self>) {
        let value = rows::category_value(t);
        let id = t.id.clone();
        let offer = crate::register::category::Offer {
            credit: t.credit(),
            transfers: true,
            securities_trade: self.row_view(t).cell
                == rows::Cell::Picker {
                    value: rows::SECURITIES_TRADE.into(),
                    uncategorized: false,
                }
                || self.detail.as_ref().is_some_and(|d| {
                    d.account_type == "brokerage" && d.holdings_source.as_deref() == Some("feed")
                }),
        };
        let picker = crate::pages::editor::CategoryPicker::new(
            &self.categories,
            &self.accounts,
            &self.account_path(),
            &value,
            offer,
            window,
            cx,
            move |this: &mut Self, v, _, cx| this.choose_category(&id, v, cx),
        );
        picker.focus(window, cx);
        self.picking = Some((t.id.clone(), picker));
        cx.notify();
    }

    pub(crate) fn open_history(&mut self, t: &Tx, cx: &mut Context<Self>) {
        let name = self.row_view(t).name;
        self.sheet = Some((t.id.clone(), Sheet::History { name, lines: None }));
        self.sheet_error = None;
        let id = t.id.clone();
        self.get(
            format!("/transactions/{id}/history"),
            cx,
            move |this, r, cx| {
                let lines = r
                    .and_then(|v| {
                        serde_json::from_value::<History>(v).map_err(|e| Failure {
                            words: e.to_string(),
                            net: None,
                        })
                    })
                    .map(|h| (words::history_lines(&h), words::history_incomplete(&h)))
                    .map_err(|f| f.words);
                if let Some((sid, Sheet::History { lines: l, .. })) = &mut this.sheet
                    && *sid == id
                {
                    *l = Some(lines);
                }
                cx.notify();
            },
        );
        report::event(
            cx,
            "row_sheet",
            serde_json::json!({"sheet": "history", "id": t.id}),
        );
        cx.notify();
    }

    fn open_split(
        &mut self,
        t: &Tx,
        draft: SplitDraft,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let editor = cx.new(|cx| {
            SplitEditor::new(
                draft,
                self.categories.clone(),
                self.accounts.clone(),
                self.account_path(),
                self.currency(),
                window,
                cx,
            )
        });
        let tx = t.clone();
        let sub = cx.subscribe_in(
            &editor,
            window,
            move |this, _, ev: &SplitEditorEvent, window, cx| match ev {
                SplitEditorEvent::Save(draft) => {
                    let w = draft.request(&tx);
                    this.sheet_write(w, tx.id.clone(), window, cx);
                }
                SplitEditorEvent::Unsplit => {
                    this.sheet_write(SplitDraft::unsplit(&tx), tx.id.clone(), window, cx);
                }
                SplitEditorEvent::Cancel => this.close_sheet(window, cx),
            },
        );
        self._subscriptions.push(sub);
        self.open_sheet(t, Sheet::Split { editor }, window, cx);
    }

    fn open_sheet(&mut self, t: &Tx, sheet: Sheet, window: &mut Window, cx: &mut Context<Self>) {
        report::event(
            cx,
            "row_sheet",
            serde_json::json!({"sheet": sheet.key(), "id": t.id}),
        );
        self.sheet = Some((t.id.clone(), sheet));
        self.sheet_error = None;
        self.sheet_busy = false;
        self.focus_sheet(window, cx);
        cx.notify();
    }

    /// The sheet's first field takes the focus.
    fn focus_sheet(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.sheet.as_ref().map(|(_, s)| s) {
            Some(Sheet::Edit { inputs }) => inputs[0].update(cx, |s, cx| s.focus(window, cx)),
            Some(Sheet::Override { inputs }) => inputs[0].update(cx, |s, cx| s.focus(window, cx)),
            Some(Sheet::Memo { input }) => input.update(cx, |s, cx| s.focus(window, cx)),
            Some(Sheet::Accept { note }) => note.update(cx, |s, cx| s.focus(window, cx)),
            Some(Sheet::Split { editor }) => {
                let e = editor.clone();
                e.update(cx, |e, cx| e.focus_first(window, cx));
            }
            Some(Sheet::Void { reason, .. }) => reason.focus(window, cx),
            _ => window.focus(&self.sheet_focus, cx),
        }
    }

    pub(crate) fn close_sheet(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((_, s)) = self.sheet.take() {
            report::event(
                cx,
                "row_sheet",
                serde_json::json!({"sheet": s.key(), "closed": true}),
            );
        }
        self.sheet_error = None;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// The sheet's Save.
    pub(crate) fn sheet_save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((id, sheet)) = &self.sheet else {
            return;
        };
        let id = id.clone();
        let Some(t) = self.tx(&id) else { return };
        let mut linked: Option<TransferCandidate> = None;
        let path = self.account_path();
        let w = match sheet {
            Sheet::Edit { inputs } => {
                let [date, payee, memo, amount] =
                    inputs.clone().map(|i| i.read(cx).value().to_string());
                let d = EditDraft {
                    date,
                    payee,
                    memo,
                    amount,
                };
                if !d.amount_ok() {
                    self.sheet_error = Some("Enter an amount such as -25.00.".into());
                    cx.notify();
                    return;
                }
                match d.request(&t, &path) {
                    Some(w) => w,
                    None => return self.close_sheet(window, cx),
                }
            }
            Sheet::Memo { input } => {
                let memo = input.read(cx).value().to_string();
                match forms::memo_request(&t, &memo) {
                    Some(w) => w,
                    None => return self.close_sheet(window, cx),
                }
            }
            Sheet::Override { inputs } => {
                let [amount, date] = inputs.clone().map(|i| i.read(cx).value().to_string());
                match forms::override_request(&t, &amount, &date, &path) {
                    Some(w) => w,
                    None => return self.close_sheet(window, cx),
                }
            }
            Sheet::Void { draft, note, .. } => {
                let mut d = draft.clone();
                d.note = note.read(cx).value().to_string();
                if !d.ready() {
                    return;
                }
                d.request(&t)
            }
            Sheet::Accept { note } => forms::accept_request(&t, &note.read(cx).value()),
            Sheet::MarkPaid {
                candidates,
                picked,
                transfer,
            } => {
                let no_feed = self
                    .detail
                    .as_ref()
                    .is_some_and(|d| d.connection_id.is_none());
                if no_feed && !transfer {
                    Write::post(format!("/transactions/{id}/post"), None)
                } else {
                    let Some(row) = candidates.as_ref().and_then(|c| c.get(*picked)) else {
                        return;
                    };
                    if *transfer {
                        Write::post(
                            format!("/expected/{id}/link"),
                            Some(serde_json::json!({"posted_id": row.id})),
                        )
                    } else {
                        Write::post(
                            "/matching/match",
                            Some(serde_json::json!({"expected_id": id, "posted_id": row.id})),
                        )
                    }
                }
            }
            Sheet::LinkTransfer { auto } => {
                let Some(c) = rows::row_candidate(&t, &self.candidates).cloned() else {
                    return;
                };
                linked = Some(c.clone());
                let mut body =
                    serde_json::json!({"outgoing_id": c.outgoing_id, "incoming_id": c.incoming_id});
                if *auto {
                    body["create_rule"] = serde_json::json!(true);
                }
                Write::post("/matching/confirm-transfer", Some(body))
            }
            Sheet::History { .. } | Sheet::Split { .. } | Sheet::FindPairs { .. } => return,
        };
        // A linked pair is no longer the row's recommendation.
        if let Some(c) = linked {
            self.forget_pair(&c);
        }
        self.sheet_write(w, id, window, cx);
    }

    fn sheet_write(&mut self, w: Write, id: String, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(b) = self.backend.clone() else {
            return;
        };
        self.sheet_busy = true;
        report::event(
            cx,
            "row_write",
            serde_json::json!({"method": w.method, "path": w.path}),
        );
        send(b, w.method, w.path, w.body, cx, move |this, r, cx| {
            this.sheet_busy = false;
            match r {
                Ok(_) => {
                    report::event(cx, "row_written", serde_json::json!({"id": id, "ok": true}));
                    this.sheet = None;
                    this.sheet_error = None;
                    this.refresh(cx);
                }
                Err(f) => {
                    report::event(
                        cx,
                        "row_written",
                        serde_json::json!({"id": id, "ok": false, "error": f.words}),
                    );
                    this.sheet_error = Some(f.words.clone());
                    this.failed(&f, cx);
                }
            }
            cx.notify();
        });
    }

    /// A write without a form (a menu action, a decision, a category).
    pub(crate) fn write(&mut self, w: Write, id: String, cx: &mut Context<Self>) {
        let Some(b) = self.backend.clone() else {
            return;
        };
        self.error = None;
        report::event(
            cx,
            "row_write",
            serde_json::json!({"method": w.method, "path": w.path}),
        );
        let trade = w
            .body
            .as_ref()
            .and_then(|b| b.get("securities_trade"))
            .is_some();
        send(b, w.method, w.path, w.body, cx, move |this, r, cx| {
            match r {
                Ok(v) => {
                    report::event(cx, "row_written", serde_json::json!({"id": id, "ok": true}));
                    // Marking a row a securities trade may propose a rule (#591).
                    if trade && v.get("suggestion_id").is_some_and(|s| !s.is_null()) {
                        this.saved = Some(words::TRADE_RULE.into());
                    }
                    this.refresh(cx);
                }
                Err(f) => {
                    report::event(
                        cx,
                        "row_written",
                        serde_json::json!({"id": id, "ok": false, "error": f.words}),
                    );
                    this.corrected.remove(&id);
                    this.error = Some(f.words.clone());
                    this.failed(&f, cx);
                }
            }
            cx.notify();
        });
    }

    /// After the person's own write: read the pages in view, the account and the side reads
    /// again (the socket also brings it; this does not wait for it).
    pub(crate) fn refresh(&mut self, cx: &mut Context<Self>) {
        for p in self.pages_in_view() {
            self.paged.forget(p);
        }
        let visible = if self.visible.is_empty() {
            0..1
        } else {
            self.visible.clone()
        };
        self.fetch_wanted(visible, cx);
        self.read_account(cx);
        self.read_matching(cx);
        self.read_review_count(cx);
        crate::reads::refresh("/accounts", cx);
    }

    pub(crate) fn confirmed(&mut self, yes: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some((id, a, _)) = self.confirm.take() else {
            return;
        };
        window.focus(&self.focus, cx);
        if yes
            && let Some(t) = self.tx(&id)
            && let Some(w) = forms::action_request(&t, a)
        {
            self.write(w, id, cx);
        }
        cx.notify();
    }

    // ---- Add transaction ----------------------------------------------------------------------

    pub(crate) fn toggle_add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.adding.take().is_some() {
            window.focus(&self.focus, cx);
            cx.notify();
            return;
        }
        if !self.detail.as_ref().is_some_and(AccountDetail::can_add) {
            return;
        }
        let today = if self.today.is_empty() {
            crate::bills::dates::today()
        } else {
            self.today.clone()
        };
        let draft = AddDraft::new(&today);
        let inputs = [
            (draft.date.clone(), "YYYY-MM-DD"),
            (String::new(), ""),
            (String::new(), ""),
            (String::new(), "0.00"),
        ]
        .map(|(v, placeholder)| {
            cx.new(|cx| {
                let mut s = InputState::new(window, cx).placeholder(placeholder);
                s.set_value(v, window, cx);
                s
            })
        });
        let category = crate::pages::editor::CategoryPicker::new(
            &self.categories,
            &self.accounts,
            &self.account_path(),
            "",
            crate::register::category::Offer {
                transfers: true,
                ..Default::default()
            },
            window,
            cx,
            |this: &mut Self, v, _, cx| {
                if let Some(a) = &mut this.adding {
                    a.draft.category = v;
                }
                cx.notify();
            },
        );
        inputs[1].update(cx, |s, cx| s.focus(window, cx));
        self.saved = None;
        self.adding = Some(AddForm {
            draft,
            inputs,
            category,
            busy: false,
            error: None,
        });
        // A window too short for the parts above the register scrolls them: show the form.
        self.top_scroll.scroll_to_bottom();
        report::event(cx, "add_transaction", serde_json::json!({"open": true}));
        cx.notify();
    }

    /// The form's typed fields into its draft.
    pub(crate) fn add_draft(&self, cx: &App) -> Option<AddDraft> {
        let a = self.adding.as_ref()?;
        let [date, payee, memo, amount] = a.inputs.clone().map(|i| i.read(cx).value().to_string());
        Some(AddDraft {
            date,
            payee,
            memo,
            amount,
            ..a.draft.clone()
        })
    }

    pub(crate) fn save_add(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        // A press that arrives while it saves (an accessibility press ignores the switched-off
        // button).
        if self.adding.as_ref().is_none_or(|a| a.busy) {
            return;
        }
        let (Some(d), Some(detail), Some(b)) = (
            self.add_draft(cx),
            self.detail.clone(),
            self.backend.clone(),
        ) else {
            return;
        };
        if !d.can_save(&detail, &self.accounts) {
            return;
        }
        let today = if self.today.is_empty() {
            crate::bills::dates::today()
        } else {
            self.today.clone()
        };
        let w = d.request(&detail, &self.accounts, &today);
        let (waiting, ahead, transfer) = d.outcome(&detail, &self.accounts, &today);
        if let Some(a) = &mut self.adding {
            a.busy = true;
        }
        report::event(cx, "add_transaction", serde_json::json!({"save": w.path}));
        send(b, w.method, w.path, w.body, cx, move |this, r, cx| {
            match r {
                Ok(v) => {
                    this.adding = None;
                    // The form is gone: the register takes the focus on the next frame.
                    this.refocus = true;
                    this.saved = Some(words::saved(waiting, ahead, transfer, this.filters.view));
                    // The saved row's transfer pairs show at once as its Recommended transfer
                    // (decision 242), until its card exists (purser#1491).
                    let found = forms::saved_candidates(&v, &this.name());
                    for c in found {
                        this.forget_pair(&c);
                        this.candidates.push(c);
                    }
                    report::event(
                        cx,
                        "add_transaction",
                        serde_json::json!({"saved": true, "id": v.get("id")}),
                    );
                    this.refresh(cx);
                }
                Err(f) => {
                    if let Some(a) = &mut this.adding {
                        a.busy = false;
                        a.error = Some(f.words.clone());
                    }
                    report::event(
                        cx,
                        "add_transaction",
                        serde_json::json!({"saved": false, "error": f.words}),
                    );
                    this.failed(&f, cx);
                }
            }
            cx.notify();
        });
    }

    // ---- Sync now -----------------------------------------------------------------------------

    pub(crate) fn syncable(&self) -> bool {
        self.connection.as_ref().is_some_and(|c| c.is_live())
            && self.detail.as_ref().is_some_and(|d| d.closed_at.is_none())
    }

    pub(crate) fn sync_now(&mut self, cx: &mut Context<Self>) {
        if !self.syncable() || self.sync == Sync::Running {
            return;
        }
        let Some(conn) = self.connection.clone() else {
            return;
        };
        self.sync = Sync::Running;
        report::event(
            cx,
            "sync_now",
            serde_json::json!({"started": true, "page": "account"}),
        );
        cx.notify();
        let Some(b) = self.backend.clone() else {
            return;
        };
        send(
            b,
            "POST",
            format!("/connections/{}/sync", conn.id),
            None,
            cx,
            move |this, r, cx| {
                match r {
                    Ok(mut v) => {
                        if let Some(o) = v.as_object_mut() {
                            o.entry("connection_id").or_insert(conn.id.clone().into());
                            o.entry("provider").or_insert(conn.provider.clone().into());
                            o.entry("ok").or_insert(true.into());
                        }
                        let line = serde_json::from_value::<crate::accounts::SyncEntry>(v)
                            .map(|e| crate::accounts::sync_line(&[e]).text())
                            .unwrap_or_else(|e| e.to_string());
                        report::event(cx, "sync_now", serde_json::json!({"result": line}));
                        this.sync = Sync::Done(line);
                        this.refresh(cx);
                        this.shared
                            .update(cx, |s, cx| s.refresh(shared::List::Connections, cx));
                    }
                    Err(f) => {
                        report::event(cx, "sync_now", serde_json::json!({"failed": f.words}));
                        this.sync = Sync::Failed(f.words.clone());
                        this.failed(&f, cx);
                    }
                }
                cx.notify();
            },
        );
    }

    // ---- agent re-reads -------------------------------------------------------------------------

    /// Rows an agent's change request named: read them again and glow them, with the agent's
    /// name, through the same [`Glows`] the live updates use (polling has no row notices).
    fn reread(&mut self, ids: Vec<String>, by_agent: bool, cx: &mut Context<Self>) {
        let synthetic = self.backend.as_ref().is_some_and(Backend::is_synthetic);
        let agent = store::global(cx).and_then(|s| s.read(cx).backend());
        let account = self.account_id().map(String::from).unwrap_or_default();
        for id in ids {
            // On synthetic data the agent's stand-in server holds the change; on a server the
            // detail read (with the account, so the amount is this account's side).
            let path = if synthetic {
                api::routes::transaction(&id)
            } else {
                format!("{}?account={account}", api::routes::transaction(&id))
            };
            let Some(agent) = agent.clone() else { return };
            let fut = agent.get(&path);
            cx.spawn(async move |this, cx| {
                let Ok(body) = fut.await else { return };
                this.update(cx, |p, cx| p.reread_done(id, body, by_agent, cx))
                    .ok();
            })
            .detach();
        }
    }

    fn reread_done(&mut self, id: String, body: Value, by_agent: bool, cx: &mut Context<Self>) {
        let Some(old) = self.tx(&id) else { return };
        // The server's detail is a whole row; the synthetic agent's answer is the core fields.
        let new = if body.get("category_path").is_some() || body.get("postings").is_some() {
            serde_json::from_value::<Tx>(body).unwrap_or_else(|_| old.clone())
        } else {
            let s = |k: &str| body.get(k).and_then(Value::as_str).map(String::from);
            Tx {
                payee: s("payee").or(old.payee.clone()),
                date: s("date").unwrap_or(old.date.clone()),
                amount: s("amount").or(old.amount.clone()),
                ..old.clone()
            }
        };
        let names = self.names.clone();
        let (old_core, new_core) = (
            old.row(&shown_name(&old, &names)),
            new.row(&shown_name(&new, &names)),
        );
        let mut previous = live::glow::Previous::between(&old_core, &new_core).unwrap_or_default();
        let mut source = if previous.is_empty() {
            "none"
        } else {
            "re-read"
        };
        if let Some((prev, _)) = self.recent.get(&id) {
            let had = previous.clone();
            previous.date = previous.date.or(prev.date.clone());
            previous.payee = previous.payee.or(prev.payee.clone());
            previous.amount = previous.amount.or(prev.amount.clone());
            previous.cleared = previous.cleared.or(prev.cleared);
            if previous != had {
                source = "head update";
            }
        }
        if previous.payee.is_none()
            && let Some(before) =
                store::global(cx).and_then(|s| s.read(cx).recorded_before("transaction", &id))
            && let Some(old) = before.get("payee").and_then(|v| v.as_str())
            && old != new_core.payee
        {
            previous.payee = Some(old.to_string());
            source = "record";
        }
        let now = Instant::now();
        if by_agent {
            self.glows.agent_changed(&id, previous, now);
        }
        self.paged.replace(new);
        let shown = self.glows.get(&id, now).map(|(g, _)| g.clone());
        report::event(
            cx,
            "row_glow",
            serde_json::json!({
                "id": id, "lit": [id],
                "agent": shown.as_ref().filter(|g| g.by_agent).map(|_| agent_panel::agent_name(cx).to_string()),
                "previous": {"payee": shown.as_ref().and_then(|g| g.previous.payee.clone())},
                "source": source,
            }),
        );
        self.glow_started(cx);
        cx.notify();
    }

    /// The row's accessible name, with what a live change did to it while it glows.
    pub(crate) fn row_label(&self, t: &Tx, v: &RowView, agent: &str, now: Instant) -> String {
        let core = t.row(&v.name);
        let mut label = v.spoken(&core, &self.names);
        if let Some((g, _)) = self.glows.get(&t.id, now) {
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

    // ---- the frame-timing run -------------------------------------------------------------------

    /// One frame of the gate's scroll timing run (DESIGN.md §11).
    pub(crate) fn bench_frame(&mut self, window: &mut Window) {
        let n = self.paged.len();
        let Some(run) = self.bench.as_mut() else {
            return;
        };
        if n == 0 {
            return;
        }
        run.recorder.tick(Instant::now());
        match run.recorder.phase() {
            Phase::Fling => {
                let max = (n as f32 * ROW_HEIGHT - 400.0).max(0.0);
                let y = (run.recorder.frame as f32 * bench::FLING_STEP_PX) % max.max(1.0);
                self.scroll
                    .0
                    .borrow()
                    .base_handle
                    .set_offset(point(px(0.0), px(-y)));
            }
            Phase::Jumps => {
                run.seed = run
                    .seed
                    .wrapping_mul(6364136223846793005)
                    .wrapping_add(1442695040888963407);
                self.scroll
                    .scroll_to_item((run.seed >> 33) as usize % n, ScrollStrategy::Top);
            }
            Phase::Done => {
                let result = serde_json::json!({
                    "rows": n,
                    "row_height_px": ROW_HEIGHT,
                    "fling_step_px": bench::FLING_STEP_PX,
                    "fling": bench::stats(&run.recorder.fling),
                    "jumps": bench::stats(&run.recorder.jumps),
                    "scale_factor": window.scale_factor(),
                    "viewport": format!("{:?}", window.viewport_size()),
                });
                let _ = std::fs::write(
                    &run.out,
                    serde_json::to_string_pretty(&result).unwrap_or_default(),
                );
                let exit = run.exit;
                self.bench = None;
                if exit {
                    std::process::exit(0);
                }
                return;
            }
        }
        window.request_animation_frame();
    }
}

/// What the in-process walkthroughs read of the page.
impl AccountPage {
    /// The read's total, once the first page came.
    /// The Balance chart (tests).
    pub fn chart(&self) -> Option<&Entity<ChartView>> {
        self.chart.as_ref()
    }

    pub fn total(&self) -> Option<usize> {
        self.paged.total()
    }

    /// The focused row: its position and its row (when its page is held).
    pub fn focused_row(&self) -> (usize, Option<Tx>) {
        (self.selected, self.paged.get(self.selected).cloned())
    }

    /// Every held row, in no particular order.
    pub fn held(&self) -> Vec<Tx> {
        self.paged.held().cloned().collect()
    }

    /// The open side sheet's kind ("edit", "void", "history", …).
    pub fn sheet_key(&self) -> Option<&'static str> {
        self.sheet.as_ref().map(|(_, s)| s.key())
    }

    /// The open split editor, if any.
    pub fn split_editor(&self) -> Option<Entity<SplitEditor>> {
        match self.sheet.as_ref() {
            Some((_, Sheet::Split { editor })) => Some(editor.clone()),
            _ => None,
        }
    }

    /// The open row menu's items, as their keys ("ask", "change", "history", "void", …).
    pub fn menu_keys(&self) -> Option<Vec<String>> {
        self.menu.as_ref().map(|m| {
            m.items
                .iter()
                .map(|i| match i {
                    MenuItem::Act(a) => a.key().to_string(),
                    other => format!("{other:?}").to_lowercase(),
                })
                .collect()
        })
    }

    pub fn filters(&self) -> Filters {
        self.filters.clone()
    }

    pub fn saved_words(&self) -> Option<String> {
        self.saved.clone()
    }

    /// The row whose category picker is open, and set its value as choosing does.
    pub fn choose_category_for_test(&mut self, value: &str, cx: &mut Context<Self>) -> bool {
        let Some((id, _)) = self
            .picking
            .as_ref()
            .map(|(id, p)| (id.clone(), p.value(cx)))
        else {
            return false;
        };
        self.choose_category(&id, value.to_string(), cx);
        true
    }

    /// Give the register the focus on the next frame, as closing a sheet does.
    pub fn focus_register_for_test(&mut self, cx: &mut Context<Self>) {
        self.refocus = true;
        cx.notify();
    }

    /// Choose the Add form's category, as choosing it does.
    pub fn add_category_for_test(&mut self, value: &str, cx: &mut Context<Self>) {
        if let Some(a) = &mut self.adding {
            a.draft.category = value.to_string();
        }
        cx.notify();
    }

    /// "Changed from X · Undo" is offered on this row.
    pub fn corrected_from(&self, id: &str) -> Option<String> {
        self.corrected.get(id).cloned()
    }

    /// How many pages of rows are held.
    /// The synthetic stand-in's requests so far, "METHOD path" (tests).
    pub fn synthetic_requests(&self) -> Vec<String> {
        match &self.backend {
            Some(Backend::Synthetic(s)) => s
                .lock()
                .map(|s| s.requests.iter().cloned().collect())
                .unwrap_or_default(),
            _ => Vec::new(),
        }
    }

    /// A write made elsewhere on the synthetic stand-in, as another client would (tests).
    pub fn synthetic_write(&self, method: &str, path: &str, body: Value) {
        if let Some(Backend::Synthetic(s)) = &self.backend
            && let Ok(mut s) = s.lock()
        {
            let _ = s.handle(method, path, Some(&body));
        }
    }

    /// The row's glow, while it glows (tests).
    pub fn glowing(&self, id: &str) -> bool {
        self.glows.get(id, Instant::now()).is_some()
    }

    /// A held row by id (tests).
    pub fn tx_for_test(&self, id: &str) -> Option<Tx> {
        self.tx(id)
    }

    /// The bank row the first proposed match is for (tests).
    pub fn proposed_row(&self) -> Option<String> {
        self.proposed.first().map(|m| m.posted_id.clone())
    }

    /// Where a held row is in the register (tests).
    pub fn position_of(&self, id: &str) -> Option<usize> {
        self.paged.position(id)
    }

    pub fn pages_held(&self) -> usize {
        self.paged.held().count().div_ceil(PAGE)
    }

    /// How far the register is scrolled, and the parts above it (only a window too short for
    /// them scrolls those), in logical pixels.
    pub fn scrolled(&self) -> (f32, f32) {
        let register = self.scroll.0.borrow().base_handle.offset().y.as_f32();
        (-register, -self.top_scroll.offset().y.as_f32())
    }

    /// The register rows in view.
    pub fn rows_in_view(&self) -> usize {
        self.page_rows()
    }

    /// How many page reads the register has started since it opened.
    pub fn page_reads(&self) -> usize {
        self.page_reads
    }
}

/// A row's name as the register shows it (a transfer by its other account).
/// The accounts whose registers are kept for their next visit, the most recently closed last
/// (tests).
pub fn kept_accounts(cx: &App) -> Vec<String> {
    shared::kept_accounts(cx)
}

fn shown_name(t: &Tx, names: &Names) -> String {
    rows::view(
        t,
        &rows::Context {
            names: Some(names),
            ..rows::Context::default()
        },
    )
    .name
}

/// The bank rows that may pay an expected row (the web's `PaidPicker`): pending and posted
/// rows of the same account within two weeks either side.
fn paid_candidates_path(t: &Tx, account_path: &str) -> String {
    let day = crate::bills::dates::parse(&t.date).unwrap_or(0);
    let start = crate::bills::dates::iso(day - 14);
    let end = crate::bills::dates::iso(day + 14);
    crate::bills::with_query(
        "/transactions",
        &[
            ("account", account_path),
            ("status", "pending"),
            ("status", "posted"),
            ("start", &start),
            ("end", &end),
            ("limit", "50"),
        ],
    )
}

impl Focusable for AccountPage {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Page for AccountPage {
    fn route(&self) -> Route {
        self.route.clone()
    }

    fn commands(&self) -> &'static [CommandId] {
        if self.syncable() {
            &[
                CommandId::Search,
                CommandId::AddItem,
                CommandId::ToggleChart,
                CommandId::SyncNow,
            ]
        } else {
            &[
                CommandId::Search,
                CommandId::AddItem,
                CommandId::ToggleChart,
            ]
        }
    }

    fn add_label(&self) -> Option<&'static str> {
        Some("Add transaction")
    }

    fn hints(&self) -> &'static [CommandId] {
        &[
            CommandId::SelectNext,
            CommandId::ExtendNext,
            CommandId::OpenItem,
            CommandId::Search,
            CommandId::AddItem,
        ]
    }

    fn run_command(&mut self, id: CommandId, window: &mut Window, cx: &mut Context<Self>) -> bool {
        match id {
            CommandId::Search => {
                self.show_controls();
                self.search.update(cx, |s, cx| s.focus(window, cx));
                true
            }
            CommandId::AddItem => {
                if self.adding.is_none() {
                    self.toggle_add(window, cx);
                }
                true
            }
            CommandId::SyncNow => {
                self.sync_now(cx);
                true
            }
            CommandId::ToggleChart if self.chart.is_some() => {
                self.toggle_chart(window, cx);
                true
            }
            _ => false,
        }
    }

    fn anchor(&self, window: &Window, cx: &App) -> Option<Anchor> {
        if let Some(a) = self
            .chart
            .as_ref()
            .and_then(|c| c.read(cx).anchor(window, cx))
        {
            return Some(a);
        }
        if !self.focus.contains_focused(window, cx) {
            return None;
        }
        self.row_anchor(self.selected)
    }

    fn anchors(&self, window: &Window, cx: &App) -> Vec<Anchor> {
        if let Some(a) = self
            .chart
            .as_ref()
            .and_then(|c| c.read(cx).anchor(window, cx))
        {
            return vec![a];
        }
        if !self.focus.contains_focused(window, cx) {
            return Vec::new();
        }
        if self.extra.is_empty() {
            return self.row_anchor(self.selected).into_iter().collect();
        }
        self.extra
            .iter()
            .filter_map(|&ix| self.row_anchor(ix))
            .take(api::MAX_ANCHORS)
            .collect()
    }

    fn reveal(
        &mut self,
        kind: &str,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if kind == "account" && self.account_id() == Some(id) {
            window.focus(&self.focus, cx);
            return true;
        }
        if kind != "transaction" {
            return false;
        }
        if self.select_id(id, cx) {
            window.focus(&self.focus, cx);
            report::event(
                cx,
                "row_revealed",
                serde_json::json!({"id": id, "row": self.selected, "how": "held"}),
            );
            return true;
        }
        if self.paged.total().is_none() {
            self.pending_reveal = Some(id.to_string());
            return true;
        }
        false
    }

    fn open_transaction(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        window.focus(&self.focus, cx);
        if self.paged.total().is_none() {
            self.pending_reveal = Some(id.to_string());
        } else {
            self.reveal_row(id.to_string(), cx);
        }
        true
    }

    fn entities_changed(
        &mut self,
        entities: &[(String, String)],
        agent: Option<&str>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let held: HashSet<String> = self.paged.held().map(|t| t.id.clone()).collect();
        let ids: Vec<String> = entities
            .iter()
            .filter(|(k, id)| k == "transaction" && held.contains(id))
            .map(|(_, id)| id.clone())
            .collect();
        if !ids.is_empty() {
            self.reread(ids, agent.is_some(), cx);
        }
    }
}
