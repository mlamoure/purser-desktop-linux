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

pub(crate) mod cards;
mod history;
use history::HistoryRead;
mod forecast;
mod loan;
pub(crate) mod options;
mod posted;
mod property;
mod recommendation;
pub(crate) mod shared;
mod transfers;
mod view;
pub(crate) use view::{compact_row_width, register_inset};

use crate::agent::{api, store};
use crate::bench::{self, Phase, Recorder};
use crate::bills::Failure;
use crate::bills::api::BankTextOffer;
use crate::charts::{ChartEvent, ChartView, Opened, Request, read::BalanceQuery, read::Day};
use crate::commands::{self, CommandId};
use crate::kit::payee_field::PayeeField;
use crate::live::{self, LiveEvent, glow::Glows};
use crate::nav::Route;
use crate::pages::Page;
use crate::pages::bank_text_offer::{OfferEvent, OfferField};
use crate::pages::editor::{SplitEditor, SplitEditorEvent};
use crate::pages::selection_total::{Press, SelectionTotal};
use crate::payees::{Payee, Source};
use crate::register::forms::{self, AddDraft, EditDraft, Request as Write, SplitDraft};
use crate::register::layout;
use crate::register::locate::{self, Seek, Step};
use crate::register::order::{Order, SortBy};
use crate::register::rows::{self, Action, Decision, Names, RowView};
use crate::register::views::{Filters, Shown, View, date_presets};
use crate::register::window::{PAGE, Paged};
use crate::register::wire::{
    AccountDetail, History, Named, ProposedMatch, TransferCandidate, Tx, TxPage, list,
};
use crate::register::{Backend, synthetic, words};
use crate::report;
use crate::shell::agent_panel::{self, Anchor, AskKind};
use crate::shell::state::AppState;
use crate::totals::Picked;
use gpui::{
    App, AppContext as _, Context, Entity, FocusHandle, Focusable, Global, ScrollStrategy,
    Subscription as GpuiSubscription, Task, UniformListScrollHandle, Window, point, px,
};
use gpui_component::input::{InputEvent, InputState};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub use crate::pages::register_row::ROW_HEIGHT;

/// The register's own height besides its rows: the column heads (28 px) and its border.
pub(crate) const REGISTER_CHROME: f32 = 30.0;

/// The account page as the person left it, for Back and Forward (`Page::save_view`, L80): the
/// filters (view, status, dates, Needs review, Show voided), the search text, a brokerage
/// account's tab, the focused row and the register's scroll.
pub struct AccountView {
    pub filters: Filters,
    pub search: String,
    pub part: Part,
    pub row: Option<String>,
    /// Where that row was: how it is found again under another order than the usual one.
    pub index: usize,
    pub scroll: gpui::Point<gpui::Pixels>,
}

/// A brokerage account's tabs (the web's `AccountRegister.tsx` for a brokerage account): the
/// Investments views scoped to the account, and its register.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Investments(crate::pages::investments::AccountTab),
    Register,
}

impl Part {
    pub const BROKERAGE: [(Part, &'static str); 8] = {
        use crate::pages::investments::AccountTab as T;
        [
            (Part::Investments(T::Holdings), "Holdings"),
            (Part::Investments(T::Performance), "Performance"),
            (Part::Investments(T::Allocation), "Allocation"),
            (Part::Investments(T::Tax), "Tax"),
            (Part::Investments(T::Positions), "Positions"),
            (Part::Investments(T::Vesting), "Vesting"),
            (Part::Investments(T::Realized), "Realized gains"),
            (Part::Register, "Register"),
        ]
    };
}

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
        Backend::Synthetic(ref s) => {
            let wait = s.lock().ok().and_then(|s| match method {
                "PATCH" if path.starts_with("/schedules/") => s.slow_bank_text,
                "POST" if path.ends_with("/reconcile") => s.slow_reconcile,
                _ => None,
            });
            let r = futures::executor::block_on(backend.send(method, path, body));
            cx.spawn(async move |weak, cx| {
                if let Some(wait) = wait {
                    cx.background_executor().timer(wait).await;
                }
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

/// The register's date presets as the date control takes them.
pub(crate) fn presets(today: &str) -> Vec<crate::kit::filters::Preset> {
    date_presets(today)
        .into_iter()
        .map(|(label, start, end)| crate::kit::filters::Preset {
            label: label.into(),
            start: Some(start),
            end: Some(end),
        })
        .collect()
}

/// A failed request as the sentence a person reads (§17.4 "Feedback"): what went wrong and
/// what to do, the server's own explanation where it gave one, never "the server answered 404".
pub(crate) fn sentence(f: &Failure) -> String {
    match &f.net {
        Some(net) => crate::kit::notice::error_sentence(net).0,
        None => f.words.clone(),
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

/// A row's side sheet (L47).
pub(crate) enum Sheet {
    Suggested {
        card: String,
        detail: Option<Value>,
        rejecting: bool,
    },
    Posted {
        original: Box<Tx>,
        /// Payee, memo and amount at 1, 2 and 3 (0 is unused: the date is `date`).
        inputs: [Entity<InputState>; 4],
        payee: PayeeField,
        date: Entity<crate::kit::date_field::DateField>,
        picker: crate::pages::editor::CategoryPicker,
    },
    Review {
        review: crate::register::correction::Review,
        memo: Option<Value>,
        previous: Box<Sheet>,
    },
    History {
        name: String,
        lines: Option<Result<HistoryRead, String>>,
    },
    Edit {
        /// Payee, memo and amount at 1, 2 and 3 (0 is unused: the date is `date`).
        inputs: [Entity<InputState>; 4],
        payee: PayeeField,
        date: Entity<crate::kit::date_field::DateField>,
    },
    Override {
        /// The amount at 0 (1 is unused: the date is `date`).
        inputs: [Entity<InputState>; 2],
        date: Entity<crate::kit::date_field::DateField>,
    },
    Void {
        note: Entity<InputState>,
    },
    Accept {
        note: Entity<InputState>,
    },
    Split {
        editor: Entity<SplitEditor>,
    },
    MarkPaid {
        /// The menu's command that opened it: Mark paid, Find payment or Find transfer.
        by: Action,
        pay: Pay,
        /// The bank rows that may pay it (none to list where it picks none); None while they
        /// load.
        candidates: Option<Vec<Tx>>,
        picked: usize,
    },
    LinkTransfer(Box<transfers::Link>),
    Partners {
        target: String,
        rows: Option<Vec<Value>>,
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

/// What pays an expected row in the [`Sheet::MarkPaid`] sheet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Pay {
    /// No bank row will come: it posts as entered.
    AsEntered,
    /// On a loan or property with a feed no bank row has to come: the server enters it as
    /// pending, so that one can still match it (purser#1660).
    AsPending,
    /// A bank row of this account, near its date.
    BankRow,
    /// A bank row of either account of the transfer, from the server's own search.
    TransferRow,
}

impl Pay {
    /// What Mark paid does on a row (the web's `openPaid`). A row posts as entered only when none
    /// of its accounts has a bank feed: a transfer whose other account has one waits for that
    /// account's bank row, and the server refuses to post it (purser#1609).
    fn of(stays_pending: bool, fed: bool, other_side_fed: bool) -> Self {
        match (stays_pending, fed, other_side_fed) {
            (true, ..) => Pay::AsPending,
            (_, true, _) => Pay::BankRow,
            (_, false, true) => Pay::TransferRow,
            (_, false, false) => Pay::AsEntered,
        }
    }

    /// The request that records it without picking a bank row.
    fn write(self, id: &str) -> Option<Write> {
        match self {
            Pay::AsEntered => Some(Write::post(format!("/transactions/{id}/post"), None)),
            Pay::AsPending => Some(Write::post(
                format!("/expected/{id}/settle"),
                Some(serde_json::json!({})),
            )),
            Pay::BankRow | Pay::TransferRow => None,
        }
    }

    pub(crate) fn picks(self) -> bool {
        matches!(self, Pay::BankRow | Pay::TransferRow)
    }
}

impl Sheet {
    pub(crate) fn title(&self) -> &'static str {
        match self {
            Sheet::Posted { .. } => "Edit transaction",
            Sheet::Review { .. } => "Review transaction edit",
            Sheet::Suggested { .. } => "Recommended split",
            Sheet::History { .. } => "History",
            Sheet::Edit { .. } => "Edit this entry",
            Sheet::Override { .. } => "Override this occurrence",
            Sheet::Void { .. } => "Void this transaction",
            Sheet::Accept { .. } => "Accept the reconciliation adjustment",
            Sheet::Split { .. } => "Split",
            Sheet::MarkPaid {
                by: Action::FindTransfer,
                ..
            } => "Find transfer",
            Sheet::MarkPaid {
                by: Action::FindPayment,
                ..
            } => "Find payment",
            Sheet::MarkPaid { .. } => "Mark paid",
            Sheet::LinkTransfer(_) => "Link transfer",
            Sheet::Partners { .. } => "Transfer partners",
            Sheet::FindPairs { .. } => "Find transfer",
            Sheet::Memo { .. } => "Memo",
        }
    }

    pub(crate) fn key(&self) -> &'static str {
        match self {
            Sheet::History { .. } => "history",
            Sheet::Posted { .. } => "posted-edit",
            Sheet::Review { .. } => "review-edit",
            Sheet::Suggested { .. } => "recommended-split",
            Sheet::Edit { .. } => "edit",
            Sheet::Override { .. } => "override",
            Sheet::Void { .. } => "void",
            Sheet::Accept { .. } => "accept",
            Sheet::Split { .. } => "split",
            Sheet::MarkPaid { .. } => "paid",
            Sheet::LinkTransfer(_) => "link",
            Sheet::Partners { .. } => "partners",
            Sheet::FindPairs { .. } => "find-pairs",
            Sheet::Memo { .. } => "memo",
        }
    }
}

/// The row menu's items: the agent's two first, then History, then the row's own actions, and
/// Copy (the selected rows, as Ctrl+C) before the destructive ones.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MenuItem {
    Ask,
    Change,
    History,
    Category,
    Copy,
    Act(Action),
}

impl MenuItem {
    /// The item's name in selectors, events and tests ("ask", "history", "void", …).
    pub fn key(self) -> String {
        match self {
            MenuItem::Act(a) => a.key().to_string(),
            other => format!("{other:?}").to_lowercase(),
        }
    }
}

/// The open row menu (`kit::menu`, issue #81): the row it belongs to and its items.
pub(crate) struct Menu {
    pub ix: usize,
    pub list: crate::kit::menu::Menu<MenuItem>,
}

/// The Add transaction form, in the side sheet (issue #81, L77).
pub(crate) struct AddForm {
    /// Transactions' Add transaction (a hosted page): the account it adds to, first.
    pub account: Option<crate::pages::bills::widgets::Choice>,
    pub draft: AddDraft,
    pub date: Entity<crate::kit::date_field::DateField>,
    /// Payee, memo, amount.
    pub inputs: [Entity<InputState>; 3],
    /// The payee's field, over `inputs[0]`: it completes from the ledger's payees.
    pub payee: PayeeField,
    /// The payee taken from its list and the category that came with it (server #1591).
    pub listed: Option<Payee>,
    /// `draft.category` came with `listed`: the person has not chosen one.
    pub category_filled: bool,
    pub category: crate::pages::editor::CategoryPicker,
    /// The sheet's own focus (Ctrl+Enter and Esc while no field has it).
    pub focus: FocusHandle,
    /// Where the focus goes back to when the sheet closes (the register or the button).
    pub back: crate::kit::sheet::Return,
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
    forecast: Option<Entity<forecast::Details>>,
    /// Account options and a loan's or an asset's cards (`cards.rs`).
    options: Option<Entity<cards::Cards>>,
    /// A brokerage account's part on screen (the web's account tabs); every other account
    /// shows its register.
    pub(crate) part: Part,
    /// A brokerage account's Investments views, scoped to it (made when the account reads as
    /// a brokerage account).
    pub(crate) investments: Option<Entity<crate::pages::investments::InvestmentsPage>>,
    /// A loan with terms shows its payoff chart: the balance chart and its Show chart go, as the
    /// web's (set each frame from the cards).
    pub(crate) payoff_instead: bool,
    /// The register was asked for before the account read (a transaction to show): a brokerage
    /// account then opens on its Register tab.
    pub(crate) register_asked: bool,
    add_requested: bool,
    pub(crate) route: Route,
    pub(crate) state: Entity<AppState>,
    pub(crate) focus: FocusHandle,
    /// Hosted by another list ([`AccountPage::hosted`]): no page of its own.
    pub(crate) hosted: bool,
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
    /// The forecast this visit was opened with (View forecast): not a choice to remember.
    forecast_asked: Option<u32>,
    /// What the chart opened with before the account's type was known, until its read says it.
    chart_unsettled: Option<BalanceQuery>,
    /// The window is too short for the chart and the register's eight rows.
    pub(crate) chart_short: bool,
    /// The last frame drew a match's bank text or the last write's notice above the register.
    passing_drawn: bool,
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
    /// The next try of the account's own read, when it could not reach the server.
    detail_retry: Option<gpui::Task<()>>,
    pub(crate) categories: Vec<Named>,
    pub(crate) accounts: Vec<Named>,
    pub(crate) names: Names,
    pub(crate) candidates: Vec<TransferCandidate>,
    pub(crate) proposed: Vec<ProposedMatch>,
    pub(crate) ai_configured: bool,
    pub(crate) connection: Option<crate::accounts::ApiConnection>,
    pub(crate) sync: Sync,
    pub(crate) review_count: i64,
    /// Split entries wait for this account's bank rows (`/merges`): Merge… shows.
    pub(crate) merges_waiting: bool,
    pub(crate) filters: Filters,
    pub(crate) search: Entity<InputState>,
    pub(crate) dates: Entity<crate::kit::filters::DateRange>,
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
    /// The selected rows (Shift-click, Ctrl-click, Shift+J/K), by id: a row the list gains or
    /// loses meanwhile does not move the selection to another row.
    pub(crate) extra: Picked,
    /// How many rows are selected and their total, for the status line.
    total: Entity<SelectionTotal>,
    pending_reveal: Option<String>,
    /// The row to select, by its place, once the first page is read (Back to a sorted list).
    pending_row: Option<usize>,
    /// The register's scroll to restore once its first page is read (Back, L80).
    pending_scroll: Option<gpui::Point<gpui::Pixels>>,
    /// A row whose History opens once it is read (`open_history_of`).
    pending_history: Option<String>,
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
    pending_edit: Option<String>,
    last_edit: Option<String>,
    pub(crate) sheet_busy: bool,
    pub(crate) sheet_error: Option<String>,
    pub(crate) sheet_focus: FocusHandle,
    pub(crate) adding: Option<AddForm>,
    /// The row whose category picker is open.
    pub(crate) picking: Option<(String, crate::pages::editor::CategoryPicker)>,
    /// "Saved.", "Transaction edit saved." …: the line under the filters.
    pub(crate) saved: Option<String>,
    /// The bank text the last match offered its schedule (purser#1622).
    offer: Option<BankTextOffer>,
    offer_field: Option<Entity<OfferField>>,
    pub(crate) error: Option<String>,
    /// A posted row recategorized here: its previous category, for "Changed from X · Undo".
    pub(crate) corrected: HashMap<String, String>,
    marking: HashSet<String>,
    /// The AI's answer for a row, in words.
    pub(crate) ai_words: HashMap<String, String>,
    /// A question before an action runs (Unlink, Skip, Delete).
    pub(crate) confirm: Option<(String, Action, &'static str)>,
    pub(crate) confirm_cancel: FocusHandle,
    /// The split card a split row shows on hover and keyboard focus (decision 210).
    pub(crate) split_cards: crate::pages::split_card::SplitCards,
    /// The schedule icons' tab stops (S8).
    pub(crate) schedule_focus: crate::pages::register_row::IconFocus,
    /// The register's date, amount and balance columns, measured from the UI font as the list
    /// draws (L52).
    pub(crate) cols: crate::pages::columns::RowWidths,
    /// The layout the column heads were drawn with this frame (narrow or whole); the rows use it.
    pub(crate) heads_compact: std::cell::Cell<bool>,
    /// How many page reads the register has started (the in-process tests count them).
    page_reads: usize,
    _subscriptions: Vec<GpuiSubscription>,
}

/// The forecast's length when an account opens for it, as the web's `?forecast=30`.
const FORECAST_DAYS: u32 = 30;

/// Where an account's chart opens: its type's default, with the forecast `asked` for this visit,
/// else the one the person last chose on this computer for accounts of its kind (L135). A closed
/// account has no forecast.
fn opening_query(
    account_type: &str,
    closed: bool,
    asked: Option<u32>,
    dir: Option<&Path>,
) -> BalanceQuery {
    let mut query = BalanceQuery::default_for(account_type, closed);
    if closed {
        return query;
    }
    let cash_flow = BalanceQuery::cash_flow(account_type);
    if asked.is_some() {
        query.forecast = asked;
    } else if let Some(saved) = dir.and_then(|d| layout::load_forecast_choice(d, cash_flow)) {
        query.forecast = saved;
    }
    query
}

/// An account to open with its forecast on and its chart shown (B4): set by
/// [`open_with_forecast`], taken by the page that opens.
struct ForecastRequest(String);
impl gpui::Global for ForecastRequest {}

/// Open account `id` with its 30-day forecast on and the chart shown, as the web's
/// `/accounts/{id}?forecast=30` does (Bills & income's View forecast).
pub fn open_with_forecast(id: String, name: String, window: &mut Window, cx: &mut gpui::App) {
    cx.set_global(ForecastRequest(id.clone()));
    crate::shell::navigate(Route::Account { id, name }, window, cx);
}

/// Whether account `id` was opened for its forecast; the request is used up.
fn take_forecast_request(id: &str, cx: &mut gpui::App) -> bool {
    let asked = cx
        .try_global::<ForecastRequest>()
        .is_some_and(|r| r.0 == id);
    if cx.has_global::<ForecastRequest>() {
        cx.remove_global::<ForecastRequest>();
    }
    asked
}

/// A hosted account page to build next (see [`AccountPage::hosted`]): the list's focus.
struct HostRequest(FocusHandle);
impl gpui::Global for HostRequest {}

/// What a hosted account page tells the list that hosts it.
#[derive(Clone, Debug)]
pub enum HostEvent {
    /// The person's write changed these rows (the list reads them again).
    Changed(Vec<String>),
    /// A transaction was added (the list reads its first page again).
    Added,
    /// The person matched a row: the bank text another match offered goes.
    Matched,
    /// The menu's "Change category…": the list opens its own picker on the row.
    PickCategory(String),
}

impl gpui::EventEmitter<HostEvent> for AccountPage {}

impl AccountPage {
    /// An account page that draws none of its own page: it acts on rows another list shows
    /// (Transactions, issue #81 finding T1) with the register's own menu, sheets, dialogs and
    /// writes, drawn over that list. `list_focus` is the list's focus: closing a menu, a sheet
    /// or a dialog gives the focus back there. It reads the account and the shared lists, never
    /// the register.
    pub fn hosted(
        account_id: String,
        name: String,
        state: Entity<AppState>,
        list_focus: FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.set_global(HostRequest(list_focus));
        Self::new(
            Route::Account {
                id: account_id,
                name,
            },
            state,
            window,
            cx,
        )
    }

    pub fn is_hosted(&self) -> bool {
        self.hosted
    }

    /// The hosted page's row (the one the list acts on), as its own one-row window.
    fn host_row(&mut self, tx: Tx) {
        self.paged = Paged::hold(tx);
        self.selected = 0;
        self.extra.clear();
    }

    /// The row's menu, at `at` (under the list's row, or at the pointer).
    pub fn host_menu(
        &mut self,
        tx: Tx,
        at: crate::kit::menu::At,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.host_row(tx);
        self.open_menu(0, Some(at), window, cx);
    }

    /// One of the row's actions (its menu's, or a key's).
    pub fn host_act(&mut self, tx: Tx, a: Action, window: &mut Window, cx: &mut Context<Self>) {
        self.host_row(tx.clone());
        self.act(&tx, a, window, cx);
    }

    /// A decision on the row's recommendation (Match, Not this one, Accept…, Link transfer…).
    pub fn host_decide(
        &mut self,
        tx: Tx,
        d: Decision,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.host_row(tx.clone());
        self.decide(&tx, d, window, cx);
    }

    /// A category picked for the row: written at once, as the register does (finding T2).
    pub fn host_category(
        &mut self,
        tx: Tx,
        value: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = tx.id.clone();
        self.host_row(tx);
        self.picked(&id, value, window, cx);
    }

    /// Something is open over the list (a menu, a sheet, a dialog, Add transaction).
    pub fn host_busy(&self) -> bool {
        self.menu.is_some()
            || self.sheet.is_some()
            || self.confirm.is_some()
            || self.adding.is_some()
    }

    /// Esc on the list with something of this page open over it: close it (true), the menu
    /// first, then a question, a sheet, Add transaction.
    pub fn host_dismiss(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.menu.is_some() {
            self.close_menu(window, cx);
        } else if self.confirm.is_some() {
            self.confirmed(false, window, cx);
        } else if self.sheet.is_some() {
            self.close_sheet(window, cx);
        } else if self.adding.is_some() {
            self.close_add(window, cx);
        } else {
            return false;
        }
        true
    }

    /// Take the result or the error the last action left, for the list to show.
    pub fn take_said(&mut self) -> (Option<String>, Option<String>) {
        (self.saved.take(), self.error.take())
    }

    /// The bank text the last match by hand offers its schedule, in its field, where the match
    /// was made: on the register, or on the list that hosts it.
    pub(crate) fn offer_field(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<OfferField>> {
        if let Some(offer) = self.offer.take() {
            let field =
                cx.new(|cx| OfferField::new("bank-text-offer", offer, true, true, window, cx));
            cx.subscribe_in(&field, window, |this, _, ev, window, cx| match ev {
                OfferEvent::Add(text) => this.add_bank_text(text.clone(), window, cx),
                OfferEvent::Close => this.close_offer(window, cx),
                OfferEvent::Edited => {}
            })
            .detach();
            self.offer_field = Some(field);
        }
        self.offer_field.clone()
    }

    fn close_offer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.offer_field = None;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// "Also match this bank text next time": the schedule takes what the field holds; a refusal
    /// is said under it in the server's words.
    fn add_bank_text(&mut self, text: String, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(b), Some(field)) = (self.backend.clone(), self.offer_field.clone()) else {
            return;
        };
        field.update(cx, |f, cx| f.set_state(true, None, cx));
        let (path, body) = field.read(cx).offer.request(&text);
        report::event(cx, "bank_text_added", serde_json::json!({"path": path}));
        window.focus(&self.focus, cx);
        send(b, "PATCH", path, Some(body), cx, move |this, r, cx| {
            // Another match may have put its own offer here meanwhile.
            let shown = this.offer_field.as_ref() == Some(&field);
            match r {
                Ok(_) => {
                    if shown {
                        this.offer_field = None;
                    }
                    this.saved = Some(field.read(cx).offer.added(&text));
                }
                Err(f) if shown => {
                    field.update(cx, |o, cx| o.set_state(false, Some(sentence(&f)), cx))
                }
                Err(f) => {
                    this.error = Some(format!(
                        "The bank text {text} was not added. {}",
                        sentence(&f)
                    ))
                }
            }
            cx.notify();
        });
    }

    /// What the schedule a write matches is called, when the write is a match (as the web): the
    /// proposed match's payee or schedule, else the row the person acted on.
    fn matching(&self, w: &Write, row: &str) -> Option<String> {
        let parts: Vec<&str> = w.path.trim_matches('/').split('/').collect();
        let proposed = match parts.as_slice() {
            ["matching", "match"] | ["expected", _, "link"] => None,
            ["matching", id, "confirm"] => self.proposed.iter().find(|m| m.id == *id),
            _ => return None,
        };
        proposed
            .and_then(|m| {
                [&m.expected_payee, &m.schedule_name]
                    .into_iter()
                    .flatten()
                    .find(|n| !n.is_empty())
                    .cloned()
            })
            .or_else(|| {
                let t = self.tx(row)?;
                t.payee.or(t.description)
            })
            .or(Some(String::new()))
    }

    /// Keep the bank text a match's answer offers. Only a match replaces what the last one
    /// offered; any other write leaves it, with what is typed in it.
    fn take_offer(&mut self, matched: Option<String>, answer: &Value, cx: &mut Context<Self>) {
        let offer = BankTextOffer::of(answer, matched.as_deref().unwrap_or_default());
        if matched.is_some() || offer.is_some() {
            self.offer_field = None;
            self.offer = offer;
            if self.hosted {
                cx.emit(HostEvent::Matched);
            }
        }
    }

    /// A match was made on another account's row of the list that hosts this page.
    pub(crate) fn drop_offer(&mut self) {
        self.offer = None;
        self.offer_field = None;
    }

    pub fn new(
        route: Route,
        state: Entity<AppState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let config = state.read(cx).config.clone();
        let mut chart_choice = config
            .config_dir
            .as_deref()
            .and_then(layout::load_chart_choice);
        // Opened for its forecast (Bills & income's View forecast, B4): the chart shows, this
        // visit, whatever the remembered choice.
        let for_forecast = match &route {
            Route::Account { id, .. } => take_forecast_request(id, cx),
            _ => false,
        };
        if for_forecast {
            chart_choice = Some(true);
        }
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
        let host = cx.try_global::<HostRequest>().map(|h| h.0.clone());
        if host.is_some() {
            cx.remove_global::<HostRequest>();
        }
        let forecast_asked = for_forecast.then_some(FORECAST_DAYS);
        let mut chart_unsettled = None;
        let chart = (host.is_none() && !account_id.is_empty()).then(|| {
            let account_type = state
                .read(cx)
                .session
                .account(&account_id)
                .map(|a| a.account_type.clone());
            let query = match &account_type {
                Some(t) => opening_query(t, false, forecast_asked, config.config_dir.as_deref()),
                // Hidden or closed: the account's own read says its type and whether it is
                // closed ([`AccountPage::settle_chart`]).
                None => {
                    let query = opening_query("", false, forecast_asked, None);
                    chart_unsettled = Some(query.clone());
                    query
                }
            };
            let request = Request::Balance {
                account_id: account_id.clone(),
                query,
            };
            let state = state.clone();
            let chart = cx.new(|cx| {
                // The shorter chart (#81): about 170 px of plot over the register.
                let mut c = ChartView::new(request, state, cx);
                c.set_compact(true, cx);
                c
            });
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
                ChartEvent::Forecast(days) => this.keep_forecast(*days, cx),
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
        // The register's dates: one "Any date" control with presets and two date fields (issue
        // #81, `kit::filters::DateRange`).
        let today = crate::bills::dates::today();
        let dates = cx.new(|cx| {
            crate::kit::filters::DateRange::new(
                "register-dates",
                "Any date",
                presets(&today),
                &today,
                window,
                cx,
            )
        });
        subs.push(cx.subscribe(
            &dates,
            |this, _, ev: &crate::kit::filters::DateRangeEvent, cx| {
                let crate::kit::filters::DateRangeEvent::Changed(range) = ev;
                let (a, b) = range.clone().unwrap_or_default();
                this.dates_changed(a.unwrap_or_default(), b.unwrap_or_default(), cx);
            },
        ));
        let total = cx.new(|cx| SelectionTotal::new(true, cx));
        cx.observe(&total, |_, _, cx| cx.notify()).detach();
        cx.subscribe(
            &total,
            |this: &mut Self, _, press: &Press, cx| match press {
                Press::SelectAll => this.select_all(cx),
                Press::Clear => this.select(this.selected, cx),
            },
        )
        .detach();
        let mut this = AccountPage {
            route,
            forecast: None,
            options: None,
            part: Part::Register,
            investments: None,
            register_asked: false,
            payoff_instead: false,
            add_requested: false,
            state,
            hosted: host.is_some(),
            focus: host.unwrap_or_else(|| cx.focus_handle().tab_stop(true)),
            scroll: UniformListScrollHandle::new(),
            top_scroll: gpui::ScrollHandle::new(),
            chart_box: gpui::ScrollHandle::new(),
            register_box: gpui::ScrollHandle::new(),
            chart_choice,
            forecast_asked,
            chart_unsettled,
            chart_short: false,
            passing_drawn: false,
            chart_drawn: false,
            chart_loaded: false,
            chart_height: None,
            chart_reported: None,
            top_focus: None,
            backend: None,
            today: String::new(),
            detail: None,
            detail_error: None,
            detail_retry: None,
            categories: Vec::new(),
            accounts: Vec::new(),
            names: Names::default(),
            candidates: Vec::new(),
            proposed: Vec::new(),
            ai_configured: false,
            connection: None,
            sync: Sync::Idle,
            review_count: 0,
            merges_waiting: false,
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
            extra: Picked::default(),
            total,
            pending_reveal: None,
            pending_row: None,
            pending_scroll: None,
            pending_history: None,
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
            pending_edit: None,
            last_edit: None,
            sheet_busy: false,
            sheet_error: None,
            sheet_focus: cx.focus_handle(),
            adding: None,
            picking: None,
            saved: None,
            offer: None,
            offer_field: None,
            error: None,
            corrected: HashMap::new(),
            marking: HashSet::new(),
            ai_words: HashMap::new(),
            confirm: None,
            confirm_cancel: cx.focus_handle(),
            split_cards: crate::pages::split_card::SplitCards::quiet(),
            schedule_focus: Default::default(),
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
        if self.hosted {
            return;
        }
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
        let began = live::opened(cx);
        self.detail_retry = None;
        self.get(format!("/accounts/{id}"), cx, move |this, r, cx| {
            match r.and_then(|v| {
                serde_json::from_value::<AccountDetail>(v).map_err(|e| Failure {
                    words: e.to_string(),
                    net: None,
                })
            }) {
                Ok(d) => {
                    let fed = d.has_feed();
                    this.detail = Some(d);
                    this.detail_error = None;
                    this.settle_chart(cx);
                    this.find_connection(cx);
                    if fed {
                        this.read_merges(cx);
                    }
                }
                Err(f) => {
                    this.detail_error = Some(sentence(&f));
                    if matches!(f.net.as_deref(), Some(crate::net::NetError::Unreachable(_))) {
                        this.detail_retry = Some(live::once_back(cx, began, Self::read_account));
                    }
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

    /// A brokerage account opens on its Holdings tab, as on the web, unless something asked
    /// for its register first (a transaction to show, Add transaction, a search).
    /// Needs review on, everything else as it opens (Needs attention's "Open in register").
    pub fn show_needing_review(&mut self, cx: &mut Context<Self>) {
        self.filters = Filters {
            review_only: true,
            ..Filters::default()
        };
        self.want_register();
        self.filters_changed(cx);
    }

    /// Open row `id`'s History in the side sheet (the agent panel's "Transaction history"),
    /// once the row is read and shown.
    pub fn open_history_of(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.want_register();
        match self.tx(id) {
            Some(t) => {
                self.select_id(id, cx);
                self.open_history(&t, cx);
                window.focus(&self.focus, cx);
            }
            None => {
                self.pending_reveal = Some(id.to_string());
                self.pending_history = Some(id.to_string());
            }
        }
        cx.notify();
    }

    /// Made on the first frame that knows the account is a brokerage account.
    pub(crate) fn open_investments(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(account_id) = self
            .detail
            .as_ref()
            .filter(|d| d.account_type == "brokerage")
            .map(|d| d.id.clone())
        else {
            return;
        };
        if self.investments.is_some() {
            return;
        }
        let state = self.state.clone();
        let route = Route::AccountHoldings { account_id };
        let inv =
            cx.new(|cx| crate::pages::investments::InvestmentsPage::new(state, route, window, cx));
        if !self.register_asked {
            self.part = Part::Investments(crate::pages::investments::AccountTab::Holdings);
        }
        if let Part::Investments(tab) = self.part {
            inv.update(cx, |p, cx| p.embed(tab, cx));
        }
        self.investments = Some(inv);
        cx.notify();
    }

    /// Show a brokerage account's part (its tabs).
    pub(crate) fn choose_part(&mut self, part: Part, window: &mut Window, cx: &mut Context<Self>) {
        self.part = part;
        match part {
            Part::Investments(tab) => {
                if let Some(inv) = &self.investments {
                    inv.update(cx, |p, cx| p.embed(tab, cx));
                }
            }
            Part::Register => window.focus(&self.focus, cx),
        }
        cx.notify();
    }

    /// Something needs the register (a transaction to show, Add transaction, the search): a
    /// brokerage account switches to its Register tab.
    pub(crate) fn want_register(&mut self) {
        self.register_asked = true;
        self.part = Part::Register;
    }

    /// Whether split entries wait for this account's bank rows (`GET /merges?account=`, an
    /// account with a feed; one without never has any), for Merge… beside the filters.
    fn read_merges(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.account_id().map(String::from) else {
            return;
        };
        self.get(format!("/merges?account={id}"), cx, |this, r, cx| {
            if let Ok(v) = r {
                this.merges_waiting = v.as_array().is_some_and(|a| !a.is_empty());
                cx.notify();
            }
        });
    }

    /// Merge… is offered while a split entry waits for this account's bank row (#1042, the
    /// web's `canMerge`): the account's waiting entries, or a waiting entry among the rows held.
    pub(crate) fn merge_waiting(&self) -> bool {
        self.merges_waiting
            || self
                .paged
                .held()
                .any(|t| t.split_entry.as_deref() == Some("waiting"))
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

    /// The account has a bank feed; taken to have one until it is read.
    pub(crate) fn has_feed(&self) -> bool {
        self.detail.as_ref().is_none_or(AccountDetail::has_feed)
    }

    /// Its entries wait for the bank's rows; taken to until the account is read.
    fn sends_own_rows(&self) -> bool {
        self.detail
            .as_ref()
            .is_none_or(AccountDetail::sends_own_rows)
    }

    /// An entry on the row's own account (a split's, seen from one of its lines too) is never
    /// posted by hand.
    fn stays_pending(&self, t: &Tx) -> bool {
        match t.split_account_path.as_deref() {
            Some(p) if p != self.account_path() => self
                .accounts
                .iter()
                .any(|a| a.path == p && a.stays_pending()),
            _ => self
                .detail
                .as_ref()
                .is_some_and(AccountDetail::stays_pending),
        }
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
        self.selection_changed(cx);
        self.selected = 0;
        self.glows.clear();
        self.load_started = Instant::now();
        self.scroll.scroll_to_item(0, ScrollStrategy::Top);
        self.fetch_wanted(0..1, cx);
        cx.notify();
    }

    /// A column's header was pressed: the same rows in the order it gives, from the top. The
    /// server sorts; the selection stays.
    pub(crate) fn sort_by(&mut self, column: SortBy, cx: &mut Context<Self>) {
        self.set_order(self.filters.order.pressed(column), cx);
    }

    fn set_order(&mut self, order: Order, cx: &mut Context<Self>) {
        self.filters.order = order;
        report::event(
            cx,
            "list_sorted",
            serde_json::json!({"list": "register", "by": order.by.key(),
                "ascending": order.ascending}),
        );
        self.seek = None;
        self.live.clear();
        self.menu = None;
        self.picking = None;
        let selected: &[String] = if self.extra.all { &[] } else { &self.extra.ids };
        self.paged.reorder(selected.iter().map(String::as_str));
        self.selected = 0;
        self.visible = 0..0;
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
                    sentence(&f)
                });
                let r =
                    r.and_then(|v| serde_json::from_value::<TxPage>(v).map_err(|e| e.to_string()));
                let ok = r.is_ok();
                let keep = this.pages_in_view();
                let first = this.paged.is_waiting();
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
        if let Some(ix) = self.pending_row.take() {
            self.select(ix, cx);
        }
        // Back to this page: the register's scroll as it was left.
        if let Some(offset) = self.pending_scroll.take() {
            self.scroll.0.borrow().base_handle.set_offset(offset);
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
                sentence(&f)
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
        if self.hosted {
            return;
        }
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
                self.total.update(cx, |t, cx| t.again(cx));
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
                self.selection_changed(cx);
                self.total.update(cx, |t, cx| t.again(cx));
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
        self.extra.ids.retain(|id| !change.left.contains(id));
        self.selection_changed(cx);
        self.total.update(cx, |t, cx| t.again(cx));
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

    pub fn choose_view(&mut self, view: View, shown: Shown, cx: &mut Context<Self>) {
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

    /// The dates the "Any date" control applied (empty: an open end).
    fn dates_changed(&mut self, start: String, end: String, cx: &mut Context<Self>) {
        if self.filters.start == start && self.filters.end == end {
            return;
        }
        self.filters.start = start;
        self.filters.end = end;
        self.day_filter = None;
        self.filters_changed(cx);
    }

    /// Show `start` and `end` in the date control without reading again (a chart day, a
    /// cleared filter, Back).
    pub(crate) fn set_dates(
        &mut self,
        start: &str,
        end: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let day = |v: &str| Some(v.to_string()).filter(|v| !v.is_empty());
        let range = (!start.is_empty() || !end.is_empty()).then(|| (day(start), day(end)));
        self.dates
            .update(cx, |d, cx| d.set_value(range, window, cx));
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
        self.selection_changed(cx);
        self.selected = ix.min(n - 1);
        self.split_cards.moved();
        self.scroll
            .scroll_to_item(self.selected, ScrollStrategy::Nearest);
        cx.notify();
    }

    // ---- the chart's fold (#50, L55) --------------------------------------------------------------

    /// The balance chart's forecast length, in days (`None`: the forecast is off).
    pub fn chart_forecast(&self, cx: &gpui::App) -> Option<u32> {
        match self.chart.as_ref()?.read(cx).request() {
            Request::Balance { query, .. } => query.forecast,
            _ => None,
        }
    }

    /// The account's own read is here: a chart that opened without the account's type takes its
    /// range, unless the person already chose another; a closed account has no forecast.
    fn settle_chart(&mut self, cx: &mut Context<Self>) {
        let (Some(chart), Some(d)) = (self.chart.clone(), &self.detail) else {
            return;
        };
        let Request::Balance { account_id, query } = chart.read(cx).request().clone() else {
            return;
        };
        let closed = d.closed_at.is_some();
        let mut next = query.clone();
        if self.chart_unsettled.take().is_some_and(|q| q == query) {
            let dir = self.state.read(cx).config.config_dir.clone();
            next = opening_query(&d.account_type, closed, self.forecast_asked, dir.as_deref());
        }
        if closed {
            next.forecast = None;
        }
        chart.update(cx, |c, cx| {
            c.set_no_forecast(closed, cx);
            if next != query {
                let request = Request::Balance {
                    account_id,
                    query: next,
                };
                c.load(request, cx);
            }
        });
    }

    /// The person chose a forecast length: the next account of this kind opens with it (L135).
    fn keep_forecast(&mut self, days: Option<u32>, cx: &mut Context<Self>) {
        self.chart_unsettled = None;
        let state = self.state.read(cx);
        let account_type = match (&self.detail, self.account_id()) {
            (Some(d), _) => Some(d.account_type.clone()),
            (None, Some(id)) => state.session.account(id).map(|a| a.account_type.clone()),
            _ => None,
        };
        if let (Some(dir), Some(t)) = (&state.config.config_dir, account_type)
            && let Err(e) = layout::save_forecast_choice(dir, BalanceQuery::cash_flow(&t), days)
        {
            log::warn!("could not remember the forecast range: {e}");
        }
    }

    /// Whether the chart shows: the person's choice; until they make one, a window too short for
    /// it and eight register rows folds it.
    pub fn chart_shown(&self) -> bool {
        self.chart.is_some()
            && !self.payoff_instead
            && self.chart_choice.unwrap_or(!self.chart_short)
    }

    /// A loan or an asset (its cards above the register): the whole page scrolls as one, cards
    /// first, then the register, rather than the register alone (#81, amends L55 for them).
    pub(crate) fn page_scrolls(&self) -> bool {
        self.detail
            .as_ref()
            .is_some_and(|d| cards::takes_main_action(&d.account_type))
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
            && let Err(e) = layout::save_chart_choice(dir, show)
        {
            log::warn!("could not remember whether the chart shows: {e}");
        }
        cx.notify();
    }

    /// Fold the chart in a window too short for it and eight register rows, and bring it back
    /// when the window grows (only until the person chooses, and not while the search help, or a
    /// match's bank text and what became of it, takes room for a while). Reads where the chart
    /// and the register were drawn last frame.
    pub(crate) fn fit_chart(&mut self, window: &Window, cx: &mut Context<Self>) {
        let drawn = self.chart_box.bounds().size.height.as_f32();
        if self.chart_drawn && self.chart_loaded && drawn > 0.0 {
            self.chart_height = Some(drawn);
        }
        if self.page_scrolls() {
            // The whole page scrolls: the chart has room whatever the window.
            self.chart_short = false;
            return;
        }
        let passing = self.offer.is_some() || self.offer_field.is_some() || self.saved.is_some();
        let passed = std::mem::replace(&mut self.passing_drawn, passing);
        if passed && !passing {
            // The last frame still had it: the next one measures the layout without it.
            cx.notify();
            return;
        }
        if self.chart.is_none()
            || self.chart_choice.is_some()
            || self.help_open
            || passing
            || self.forecast_open(cx)
        {
            return;
        }
        let register = self.register_box.bounds().size.height.as_f32();
        if register <= 0.0 {
            return;
        }
        let full = self.chart_height.unwrap_or_else(layout::chart_estimate);
        // The gap between the chart and its neighbours (`gap_2`, in rems).
        let gap = window.rem_size().as_f32() * 0.5;
        let now = if self.chart_drawn { drawn + gap } else { 0.0 };
        let rows = (register - REGISTER_CHROME + now - (full + gap)) / ROW_HEIGHT;
        let short = layout::too_short(rows, self.chart_short);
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
        } else if has(self.search.focus_handle(cx)) || self.dates.read(cx).is_open() {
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
            self.add_to_selection(ix);
        }
        self.selected = next;
        self.selection_changed(cx);
        self.scroll.scroll_to_item(next, ScrollStrategy::Nearest);
        report::event(
            cx,
            "rows_selected",
            serde_json::json!({"count": self.extra.ids.len()}),
        );
        cx.notify();
    }

    /// Whether row `ix` is one of the selected rows.
    pub(crate) fn in_selection(&self, ix: usize) -> bool {
        self.paged.get(ix).is_some_and(|t| self.extra.has(&t.id))
    }

    /// Row `ix`, once read, in the selection, up to what one request to the agent takes.
    fn add_to_selection(&mut self, ix: usize) {
        if !self.extra.all && self.extra.ids.len() >= api::MAX_ANCHORS {
            return;
        }
        if let Some(t) = self.paged.get(ix) {
            self.extra.set(&t.id, true);
        }
    }

    /// Ctrl+A, Select All: every row the filters match, on every page.
    pub(crate) fn select_all(&mut self, cx: &mut Context<Self>) {
        if self.paged.is_empty() {
            return;
        }
        self.extra = Picked {
            all: true,
            ids: Vec::new(),
        };
        self.selection_changed(cx);
        cx.notify();
    }

    /// The selection changed: its count and total follow.
    fn selection_changed(&mut self, cx: &mut Context<Self>) {
        let picked = self.extra.clone();
        let account = self.account_id().unwrap_or_default();
        let query = self.filters.query(account, &self.today, 0, 0);
        let (rows, backend) = (self.paged.total(), self.backend.clone());
        self.total
            .update(cx, |t, cx| t.show(picked, query, rows, backend, cx));
    }

    pub(crate) fn toggle_row(&mut self, ix: usize, cx: &mut Context<Self>) {
        if self.extra.is_empty() && ix != self.selected {
            self.add_to_selection(self.selected);
        }
        if self.in_selection(ix) {
            if let Some(t) = self.paged.get(ix) {
                self.extra.set(&t.id, false);
            }
        } else {
            self.add_to_selection(ix);
        }
        self.selected = ix;
        self.selection_changed(cx);
        report::event(
            cx,
            "rows_selected",
            serde_json::json!({"count": self.extra.ids.len()}),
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
        if !self.filters.order.is_usual() {
            // Where a row is can be worked out by its day only: the usual order, then.
            self.pending_reveal = Some(id);
            self.set_order(Order::default(), cx);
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
        let mut view = rows::view(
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
                no_feed: !self.sends_own_rows(),
                stays_pending: self.stays_pending(t),
            },
        );
        if !self.filters.order.by_date() {
            // The balance after this row in date order: beside another neighbour it misleads.
            view.balance = None;
        }
        view
    }

    pub(crate) fn tx(&self, id: &str) -> Option<Tx> {
        self.paged.held().find(|t| t.id == id).cloned()
    }

    fn row_anchor(&self, ix: usize) -> Option<Anchor> {
        self.paged.get(ix).map(|t| self.anchor_of(t, ix))
    }

    /// `t` as the agent hears of it; `ix` is where it is in the register.
    fn anchor_of(&self, t: &Tx, ix: usize) -> Anchor {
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
        a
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
            self.open_menu(self.selected, None, window, cx);
        }
    }

    /// Open row `ix`'s menu: under the row (above it when there is no room below), or at the
    /// pointer for a right-click (`at`).
    pub(crate) fn open_menu(
        &mut self,
        ix: usize,
        at: Option<crate::kit::menu::At>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use crate::kit::menu::{At, Item};
        let Some(t) = self.paged.get(ix).cloned() else {
            return;
        };
        let v = self.row_view(&t);
        let mut items = vec![MenuItem::Ask, MenuItem::Change, MenuItem::History];
        if matches!(v.cell, rows::Cell::Picker { .. }) && !v.dimmed {
            items.push(MenuItem::Category);
        }
        if self.shows_clearing()
            && !self.marking.contains(&t.id)
            && let Some(action) = rows::clearing_action(&t)
        {
            items.push(MenuItem::Act(action));
        }
        let (kept, destructive): (Vec<Action>, Vec<Action>) =
            v.actions.iter().partition(|a| !a.destructive());
        items.extend(kept.into_iter().map(MenuItem::Act));
        items.push(MenuItem::Copy);
        items.extend(destructive.into_iter().map(MenuItem::Act));
        let agent = agent_panel::agent_name(cx);
        let key = |id: CommandId| commands::display_keys(commands::spec(id).keys);
        let list: Vec<Item<MenuItem>> = items
            .into_iter()
            .enumerate()
            .map(|(i, item)| {
                let label = match item {
                    MenuItem::Ask => format!("Ask {agent} about this"),
                    MenuItem::Change => format!("Have {agent} change this"),
                    MenuItem::History => "History".to_string(),
                    MenuItem::Category => "Change category…".to_string(),
                    MenuItem::Copy => "Copy".to_string(),
                    MenuItem::Act(a) => a.label(v.edit_words).to_string(),
                };
                let mut it = Item::new(item, item.key(), label);
                it = match item {
                    MenuItem::Ask => it.key(key(CommandId::Ask)),
                    MenuItem::Change => it.key(key(CommandId::HaveChange)),
                    MenuItem::Copy => it.key(key(CommandId::CopyRows)),
                    MenuItem::Act(Action::Edit) => it.key(key(CommandId::EditItem)),
                    MenuItem::Act(a) => {
                        let it = it.hint(a.hint());
                        if a.destructive() {
                            it.destructive()
                        } else {
                            it
                        }
                    }
                    _ => it,
                };
                // The agent's items and History, then the row's own.
                if i == 3 { it.group() } else { it }
            })
            .collect();
        self.selected = ix;
        let at = at.unwrap_or_else(|| At::Below(self.row_bounds(ix)));
        let list = crate::kit::menu::Menu::open(list, at, window, cx)
            .named("row-menu", format!("More actions for {}", v.name));
        self.menu = Some(Menu { ix, list });
        report::event(cx, "row_menu", serde_json::json!({"open": true, "row": ix}));
        cx.notify();
    }

    /// Where row `ix` was drawn last frame (window coordinates), from the register's scroll.
    fn row_bounds(&self, ix: usize) -> gpui::Bounds<gpui::Pixels> {
        let handle = self.scroll.0.borrow();
        let bounds = handle.base_handle.bounds();
        let offset = handle.base_handle.offset();
        let y = bounds.origin.y + offset.y + gpui::px(ROW_HEIGHT * ix as f32);
        gpui::Bounds::new(
            gpui::point(bounds.origin.x, y),
            gpui::size(bounds.size.width, gpui::px(ROW_HEIGHT)),
        )
    }

    /// Shift-click: the rows from the focused one to `ix` (up to the agent's limit).
    pub(crate) fn select_range(&mut self, ix: usize, cx: &mut Context<Self>) {
        let (lo, hi) = (self.selected.min(ix), self.selected.max(ix));
        self.extra.clear();
        for row in (lo..=hi).take(api::MAX_ANCHORS) {
            self.add_to_selection(row);
        }
        self.selected = ix;
        self.selection_changed(cx);
        report::event(
            cx,
            "rows_selected",
            serde_json::json!({"count": self.extra.ids.len()}),
        );
        cx.notify();
    }

    /// The selected rows (or the focused one) as the register shows them, one per line, its
    /// cells separated by tabs: date, payee, category, amount.
    pub fn rows_text(&self) -> String {
        let rows: Vec<&Tx> = if self.extra.is_empty() {
            self.paged.get(self.selected).into_iter().collect()
        } else if self.extra.all {
            let mut ixs = self.selection();
            ixs.sort_unstable();
            ixs.iter().filter_map(|&ix| self.paged.get(ix)).collect()
        } else {
            self.paged
                .rows_in_order(self.extra.ids.iter().map(String::as_str))
        };
        rows.into_iter()
            .map(|t| {
                let v = self.row_view(t);
                let category = match &v.cell {
                    rows::Cell::Picker { .. } => v.category_words(&self.names),
                    rows::Cell::Split { label, .. } => label.clone(),
                    rows::Cell::Fixed(tag) => tag.label.clone(),
                };
                [
                    crate::bills::dates::format_date(Some(&t.date)),
                    v.name.clone(),
                    category,
                    v.amount.clone(),
                ]
                .map(|c| c.replace(['\t', '\n'], " "))
                .join("\t")
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Ctrl+C and the menu's Copy: the rows' text on the clipboard.
    pub(crate) fn copy_rows(&mut self, cx: &mut Context<Self>) {
        if self.paged.get(self.selected).is_none() {
            return;
        }
        if self.extra.all && self.paged.held().count() < self.paged.len() {
            self.saved = Some(crate::totals::NOT_COPIED.into());
            cx.notify();
            return;
        }
        let text = self.rows_text();
        let n = text.lines().count();
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
        report::event(cx, "rows_copied", serde_json::json!({"count": n}));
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
            MenuItem::Category if self.hosted => cx.emit(HostEvent::PickCategory(t.id.clone())),
            MenuItem::Category => self.open_picker(&t, window, cx),
            MenuItem::Copy => self.copy_rows(cx),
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
            Action::SetCleared(cleared) => {
                let Some(account) = self.account_id().map(String::from) else {
                    return;
                };
                if !self.shows_clearing()
                    || self.backend.is_none()
                    || self.tx(&t.id).as_ref().and_then(rows::clearing_action) != Some(a)
                    || !self.marking.insert(t.id.clone())
                {
                    return;
                }
                self.write(
                    forms::clearing_request(&t.id, &account, cleared),
                    t.id.clone(),
                    cx,
                );
                cx.notify();
            }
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
            Action::RecommendedSplit => self.open_recommendation(t, window, cx),
            Action::Edit if crate::register::correction::editable(t) => {
                self.posted(t, rows::category_value(t), window, cx)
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
                let date = self.date_field(&t.date, window, cx);
                let payee = self.payee_field(&inputs[1], t, window, cx);
                self.open_sheet(
                    t,
                    Sheet::Edit {
                        inputs,
                        payee,
                        date,
                    },
                    window,
                    cx,
                );
            }
            Action::Override => {
                let inputs = [forms::edit_text(t.amount.as_deref()), t.date.clone()].map(|v| {
                    cx.new(|cx| {
                        let mut s = InputState::new(window, cx);
                        s.set_value(v, window, cx);
                        s
                    })
                });
                let date = self.date_field(&t.date, window, cx);
                self.open_sheet(t, Sheet::Override { inputs, date }, window, cx);
            }
            Action::Void => {
                let note = cx.new(|cx| InputState::new(window, cx));
                self.open_sheet(t, Sheet::Void { note }, window, cx);
            }
            Action::MarkPaid | Action::FindPayment | Action::FindTransfer => {
                let pay = match a {
                    Action::FindTransfer => Pay::TransferRow,
                    Action::FindPayment => Pay::BankRow,
                    _ => self.pay(t),
                };
                let transfer = pay == Pay::TransferRow;
                self.open_sheet(
                    t,
                    Sheet::MarkPaid {
                        by: a,
                        pay,
                        candidates: (!pay.picks()).then(Vec::new),
                        picked: 0,
                    },
                    window,
                    cx,
                );
                if pay.picks() {
                    let path = match t.split_account_path.as_deref() {
                        Some(own) if a == Action::FindPayment => {
                            paid_candidates_path(t, own, transfer)
                        }
                        _ => paid_candidates_path(t, &self.account_path(), transfer),
                    };
                    let id = t.id.clone();
                    self.get(path, cx, move |this, r, cx| {
                        if !matches!(&this.sheet,Some((sid, Sheet::MarkPaid{pay:shown,..})) if sid==&id && *shown==pay){return;}
                        let rows=match r{
                            Ok(v)=>paid_candidates(v,transfer),
                            Err(e)=>{this.failed(&e,cx);Err(sentence(&e))}
                        };
                        if let Some((_,Sheet::MarkPaid{candidates,..}))=&mut this.sheet{
                            match rows{
                                Ok(rows)=>*candidates=Some(rows),
                                Err(message)=>{this.sheet_error=Some(message);*candidates=Some(vec![]);}
                            }
                        }
                        cx.notify();
                    });
                }
            }
            Action::Split => {
                let draft = SplitDraft::of(t);
                self.open_split(t, draft, None, window, cx);
                if t.split_lines > 0 {
                    let tx = t.clone();
                    self.get(format!("/transactions/{}", t.id), cx, move |this, r, cx| {
                        if let Some((id, Sheet::Split { editor })) = &this.sheet
                            && *id == tx.id
                        {
                            match r {
                                Ok(v)
                                    if v["split"]["lines"]
                                        .as_array()
                                        .is_some_and(|lines| lines.len() >= 2) =>
                                {
                                    editor.update(cx, |e, cx| e.load_detail(&tx, &v, true, cx))
                                }
                                Ok(_) => this.sheet_error = Some(
                                    "The server returned no split details. Reload the register."
                                        .into(),
                                ),
                                Err(f) => {
                                    this.failed(&f, cx);
                                    this.sheet_error = Some(sentence(&f));
                                }
                            }
                            cx.notify();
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

    fn pay(&self, t: &Tx) -> Pay {
        let other_side_fed = t
            .transfer_account_path
            .as_ref()
            .is_some_and(|p| self.accounts.iter().any(|a| a.path == *p && a.has_feed()));
        Pay::of(
            self.stays_pending(t) && !t.is_transfer,
            self.has_feed(),
            other_side_fed,
        )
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
                if let Some(pair) = candidate {
                    self.start_link(t, pair, window, cx);
                }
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
                *found = Some(r.map(|v| list(&v)).map_err(|f| sentence(&f)));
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
            self.candidates.push(c.clone());
            self.start_link(&t, c, window, cx);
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
                    this.error = Some(sentence(&f));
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

    /// A sheet's date field, starting on `day` (§17.4: every date is the date field).
    /// The payee field of a row's edit form: the payees of the account the row is entered in
    /// come first.
    pub(crate) fn payee_field(
        &self,
        input: &Entity<InputState>,
        t: &Tx,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> PayeeField {
        let own = t.split_account_path.as_deref().or(self.account_id());
        PayeeField::new(
            input,
            Source::of(self.backend.clone()),
            own.unwrap_or_default(),
            window,
            cx,
        )
    }

    pub(crate) fn date_field(
        &self,
        day: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<crate::kit::date_field::DateField> {
        let today = if self.today.is_empty() {
            crate::bills::dates::today()
        } else {
            self.today.clone()
        };
        let day = Some(day.to_string()).filter(|d| !d.is_empty());
        cx.new(|cx| crate::kit::date_field::DateField::new("Date", day, &today, window, cx))
    }

    /// What the row's category picker offers: money in or out, transfers, Securities trade.
    pub(crate) fn picker_offer(&self, t: &Tx) -> crate::register::category::Offer {
        crate::register::category::Offer {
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
        }
    }

    fn open_picker(&mut self, t: &Tx, window: &mut Window, cx: &mut Context<Self>) {
        let value = rows::category_value(t);
        let id = t.id.clone();
        let picker = crate::pages::editor::CategoryPicker::new(
            &self.categories,
            &self.accounts,
            &self.account_path(),
            &value,
            self.picker_offer(t),
            window,
            cx,
            move |this: &mut Self, v, w, cx| this.picked(&id, v, w, cx),
        );
        picker.focus(window, cx);
        self.picking = Some((t.id.clone(), picker));
        cx.notify();
    }

    /// A category picked for row `id`: a posted linked transfer asks for its correction first,
    /// an account names a transfer's partner, anything else is written at once.
    pub(crate) fn picked(&mut self, id: &str, v: String, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(tx) = self.tx(id)
            && tx.status == "posted"
            && tx.has_linked_originals
            && tx.is_transfer
            && rows::category_value(&tx) != v
        {
            self.picking = None;
            self.posted(&tx, v, w, cx);
        } else if let Some(tx) = self.tx(id)
            && tx.waiting_for_bank != Some(true)
            && matches!(tx.status.as_str(), "posted" | "pending")
            && !tx.is_transfer
            && tx.split_lines == 0
            && let Some(target) = v.strip_prefix('[').and_then(|s| s.strip_suffix(']'))
        {
            self.partners(&tx, target, w, cx);
        } else {
            self.choose_category(id, v, cx);
        }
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
                    .map(HistoryRead::new)
                    .map_err(|f| sentence(&f));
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
        suggestion: Option<(String, Value)>,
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
        editor.update(cx, |e, cx| {
            if let Some(backend) = self.backend.clone() {
                e.attach(backend, t);
            }
            if let Some((_, detail)) = &suggestion {
                e.load_detail(t, detail, false, cx);
            } else {
                e.busy = t.split_lines > 0;
            }
        });
        let tx = t.clone();
        let sub = cx.subscribe_in(
            &editor,
            window,
            move |this, editor, ev: &SplitEditorEvent, window, cx| {
                if this.sheet_busy {
                    return;
                }
                match ev {
                    SplitEditorEvent::Save(draft) => {
                        let body = editor.read(cx).body(draft);
                        if let Some((id, _)) = &suggestion {
                            let w = recommendation::edited(id, &body);
                            this.sheet_write(w, tx.id.clone(), window, cx);
                        } else if tx.status == "posted" && tx.split_lines > 0 {
                            this.preview_posted(tx.id.clone(), body, None, cx);
                        } else {
                            let w = Write::put(format!("/transactions/{}/split", tx.id), body);
                            this.sheet_write(w, tx.id.clone(), window, cx);
                        }
                    }
                    SplitEditorEvent::Release(method, path) => this.sheet_write(
                        Write {
                            method,
                            path: path.clone(),
                            body: None,
                        },
                        tx.id.clone(),
                        window,
                        cx,
                    ),
                    SplitEditorEvent::Unsplit => {
                        this.sheet_write(SplitDraft::unsplit(&tx), tx.id.clone(), window, cx);
                    }
                    SplitEditorEvent::Cancel => this.close_sheet(window, cx),
                }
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
            Some(Sheet::Posted { inputs, .. } | Sheet::Edit { inputs, .. }) => {
                inputs[1].update(cx, |s, cx| s.focus(window, cx))
            }
            Some(Sheet::Override { inputs, .. }) => {
                inputs[0].update(cx, |s, cx| s.focus(window, cx))
            }
            Some(Sheet::Memo { input }) => input.update(cx, |s, cx| s.focus(window, cx)),
            Some(Sheet::Void { note } | Sheet::Accept { note }) => {
                note.update(cx, |s, cx| s.focus(window, cx))
            }
            Some(Sheet::Split { editor }) => {
                let e = editor.clone();
                e.update(cx, |e, cx| e.focus_first(window, cx));
            }
            _ => window.focus(&self.sheet_focus, cx),
        }
    }

    pub(crate) fn close_sheet(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.sheet_busy {
            return;
        }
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
        if self.sheet_busy {
            return;
        }
        if let Sheet::Review { review, memo, .. } = sheet {
            return self.apply_posted(id, review.body.clone(), memo.clone(), cx);
        }
        let Some(t) = self.tx(&id) else { return };
        let mut linked: Option<TransferCandidate> = None;
        let path = self.account_path();
        let w = match sheet {
            Sheet::Suggested { .. } | Sheet::Review { .. } => return,
            Sheet::Posted {
                original,
                inputs,
                date: day,
                picker,
                ..
            } => {
                let [_, payee, memo, amount] =
                    inputs.clone().map(|i| i.read(cx).value().to_string());
                let date = match day.read(cx).current(cx) {
                    Ok(d) => d.unwrap_or_default(),
                    Err(e) => {
                        self.sheet_error = Some(e);
                        cx.notify();
                        return;
                    }
                };
                let draft = EditDraft {
                    date,
                    payee,
                    memo,
                    amount,
                };
                let annotation = forms::memo_request(original, &draft.memo);
                let category = picker
                    .value(cx)
                    .unwrap_or_else(|| rows::category_value(original));
                match crate::register::correction::edit_body(original, &path, &draft, &category) {
                    Err(e) => {
                        self.sheet_error = Some(e);
                        cx.notify();
                        return;
                    }
                    Ok(Some(body)) => {
                        return self.preview_posted(id, body, annotation.and_then(|w| w.body), cx);
                    }
                    Ok(None) => match annotation {
                        Some(write) => write,
                        None => return self.close_sheet(window, cx),
                    },
                }
            }
            Sheet::Edit {
                inputs, date: day, ..
            } => {
                let [_, payee, memo, amount] =
                    inputs.clone().map(|i| i.read(cx).value().to_string());
                let date = match day.read(cx).current(cx) {
                    Ok(d) => d.unwrap_or_default(),
                    Err(e) => {
                        self.sheet_error = Some(e);
                        cx.notify();
                        return;
                    }
                };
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
            Sheet::Override { inputs, date: day } => {
                let amount = inputs[0].read(cx).value().to_string();
                let date = match day.read(cx).current(cx) {
                    Ok(d) => d.unwrap_or_default(),
                    Err(e) => {
                        self.sheet_error = Some(e);
                        cx.notify();
                        return;
                    }
                };
                match forms::override_request(&t, &amount, &date, &path) {
                    Some(w) => w,
                    None => return self.close_sheet(window, cx),
                }
            }
            Sheet::Void { note } => forms::void_request(&t, &note.read(cx).value()),
            Sheet::Accept { note } => forms::accept_request(&t, &note.read(cx).value()),
            Sheet::MarkPaid {
                pay,
                candidates,
                picked,
                ..
            } => {
                if let Some(w) = pay.write(&id) {
                    w
                } else {
                    let Some(row) = candidates.as_ref().and_then(|c| c.get(*picked)) else {
                        return;
                    };
                    if *pay == Pay::TransferRow {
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
            Sheet::Partners { .. } => return,
            Sheet::LinkTransfer(link) => {
                let Some(body) = link.body() else { return };
                linked = Some(link.pair.clone());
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
        let matched = self.matching(&w, &id);
        report::event(
            cx,
            "row_write",
            serde_json::json!({"method": w.method, "path": w.path}),
        );
        send(b, w.method, w.path, w.body, cx, move |this, r, cx| {
            this.sheet_busy = false;
            match r {
                Ok(v) => {
                    report::event(cx, "row_written", serde_json::json!({"id": id, "ok": true}));
                    this.take_offer(matched, &v, cx);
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
                    this.sheet_error = Some(sentence(&f));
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
        let matched = self.matching(&w, &id);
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
        let marking = w.method == "PUT" && w.path.ends_with("/cleared");
        send(b, w.method, w.path, w.body, cx, move |this, r, cx| {
            if marking {
                this.marking.remove(&id);
            }
            match r {
                Ok(v) => {
                    report::event(cx, "row_written", serde_json::json!({"id": id, "ok": true}));
                    this.take_offer(matched, &v, cx);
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
                    this.error = Some(sentence(&f));
                    this.failed(&f, cx);
                }
            }
            cx.notify();
        });
    }

    /// After the person's own write: read the pages in view, the account and the side reads
    /// again (the socket also brings it; this does not wait for it).
    pub(crate) fn refresh(&mut self, cx: &mut Context<Self>) {
        if self.hosted {
            // The hosting list reads its rows again; this page reads its row for its own sheets.
            let ids: Vec<String> = self.paged.held().map(|t| t.id.clone()).collect();
            cx.emit(HostEvent::Changed(ids.clone()));
            self.reread(ids, false, cx);
            self.read_matching(cx);
            crate::reads::refresh("/accounts", cx);
            return;
        }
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

    /// Transactions can arrive before the account read. Render completes the handoff.
    /// Transactions' Add transaction: the account chosen in its Account field. The form keeps
    /// what is typed; the account is read again for what the form offers.
    fn add_to(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.account_id() == Some(id.as_str()) {
            return;
        }
        let name = self
            .accounts
            .iter()
            .find(|a| a.id == id)
            .map(|a| a.name.clone())
            .unwrap_or_default();
        if let Some(a) = &self.adding {
            a.payee.set_account(&id, window, cx);
        }
        self.route = Route::Account { id, name };
        self.detail = None;
        self.read_account(cx);
        cx.notify();
    }

    /// Add transaction's Category while the person has not chosen one: the category last chosen
    /// for the payee they took from the list, while the field still names that payee (the
    /// web's, server #1591).
    fn fill_category(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(a) = &mut self.adding else { return };
        if !a.category_filled && !a.draft.category.is_empty() {
            return;
        }
        let payee = a.inputs[0].read(cx).value();
        let category = a
            .listed
            .as_ref()
            .filter(|l| l.payee == payee.as_ref())
            .and_then(|l| l.category.clone())
            .filter(|c| a.category.offers(c))
            .unwrap_or_default();
        a.category_filled = !category.is_empty();
        if a.draft.category != category {
            a.category.show(&category, window, cx);
            a.draft.category = category;
        }
        cx.notify();
    }

    pub fn open_add_from_transactions(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.add_requested = self.detail.is_none();
        if !self.add_requested && self.adding.is_none() {
            self.toggle_add(window, cx);
        }
        cx.notify();
    }

    pub(crate) fn toggle_add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.adding.is_some() {
            self.close_add(window, cx);
            return;
        }
        if !self.detail.as_ref().is_some_and(AccountDetail::can_add) {
            return;
        }
        self.want_register();
        // One sheet at a time: a row's form gives way.
        if self.sheet.is_some() {
            self.close_sheet(window, cx);
        }
        let today = if self.today.is_empty() {
            crate::bills::dates::today()
        } else {
            self.today.clone()
        };
        let draft = AddDraft::new(&today);
        let date = cx.new(|cx| {
            crate::kit::date_field::DateField::new(
                "Date",
                Some(draft.date.clone()),
                &today,
                window,
                cx,
            )
        });
        let text = |placeholder: &str, window: &mut Window, cx: &mut Context<Self>| {
            let placeholder = placeholder.to_string();
            cx.new(|cx| InputState::new(window, cx).placeholder(placeholder))
        };
        let inputs = [
            text("Corner Hardware", window, cx),
            text("What it was for", window, cx),
            crate::kit::field::money_input("", "0.00", window, cx),
        ];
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
                    a.category_filled = false;
                }
                cx.notify();
            },
        );
        let payee = PayeeField::new(
            &inputs[0],
            Source::of(self.backend.clone()),
            self.account_id().unwrap_or_default(),
            window,
            cx,
        );
        payee.on_choose(window, cx, |this: &mut Self, chosen, window, cx| {
            if let Some(a) = &mut this.adding {
                a.listed = Some(chosen.clone());
            }
            this.fill_category(window, cx);
        });
        cx.subscribe_in(&inputs[0], window, |this, _, ev: &InputEvent, w, cx| {
            if matches!(ev, InputEvent::Change) {
                this.fill_category(w, cx);
            }
        })
        .detach();
        let mut back = crate::kit::sheet::Return::default();
        back.remember(window, cx);
        // The first field without a default: the date is today's, so the payee (the web's
        // autofocus).
        inputs[0].update(cx, |s, cx| s.focus(window, cx));
        self.saved = None;
        // Hosted by Transactions: the account is the form's first field (finding T4).
        let account = self.hosted.then(|| {
            let options = self
                .accounts
                .iter()
                .filter(|a| !a.is_virtual && a.closed_at.is_none())
                .map(|a| crate::pages::bills::widgets::Opt::new(a.id.clone(), a.name.clone()))
                .collect();
            crate::pages::bills::widgets::Choice::new(
                options,
                self.account_id().unwrap_or_default(),
                true,
                window,
                cx,
                |this: &mut Self, id: String, window, cx| this.add_to(id, window, cx),
            )
        });
        self.adding = Some(AddForm {
            account,
            draft,
            date,
            inputs,
            payee,
            listed: None,
            category_filled: false,
            category,
            focus: cx.focus_handle(),
            back,
            busy: false,
            error: None,
        });
        report::event(cx, "add_transaction", serde_json::json!({"open": true}));
        cx.notify();
    }

    /// Close Add transaction; the focus goes back where it was (the register, or the button).
    pub(crate) fn close_add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(mut a) = self.adding.take() {
            a.back.restore(&self.focus, window, cx);
            cx.notify();
        }
    }

    /// The form's typed fields into its draft. A date that is not a date yet leaves the draft's
    /// date empty, so it cannot save.
    pub(crate) fn add_draft(&self, cx: &App) -> Option<AddDraft> {
        let a = self.adding.as_ref()?;
        let [payee, memo, amount] = a.inputs.clone().map(|i| i.read(cx).value().to_string());
        let date = a
            .date
            .read(cx)
            .current(cx)
            .ok()
            .flatten()
            .unwrap_or_default();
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
                    if this.hosted {
                        cx.emit(HostEvent::Added);
                    }
                    this.refresh(cx);
                }
                Err(f) => {
                    if let Some(a) = &mut this.adding {
                        a.busy = false;
                        a.error = Some(sentence(&f));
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
                        this.sync = Sync::Failed(sentence(&f));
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

    /// The open side sheet's title and the error it shows (tests).
    pub fn sheet_words(&self) -> Option<(&'static str, Option<String>)> {
        let (_, sheet) = self.sheet.as_ref()?;
        Some((sheet.title(), self.sheet_error.clone()))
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
        self.menu.as_ref().map(|m| m.list.names())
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

    /// The rows added to the selection (Shift-click, Ctrl-click, Shift+J/K), in no order.
    pub fn selection(&self) -> Vec<usize> {
        if self.extra.all {
            return (0..self.paged.len())
                .filter(|&ix| self.in_selection(ix))
                .collect();
        }
        self.extra
            .ids
            .iter()
            .filter_map(|id| self.paged.position(id))
            .collect()
    }

    /// What the status line says of the selection.
    pub fn selection_words(&self, cx: &App) -> String {
        self.total.read(cx).words()
    }

    /// Add transaction as it would save now, while its sheet is open.
    pub fn add_form(&self, cx: &App) -> Option<AddDraft> {
        self.add_draft(cx)
    }

    /// Where the open row menu was placed: under its row or at the pointer.
    pub fn menu_at(&self) -> Option<crate::kit::menu::At> {
        self.menu.as_ref().map(|m| m.list.at)
    }

    /// The open row menu's items with the key each shows ("ask" → "a").
    pub fn menu_shown_keys(&self) -> Option<Vec<(String, Option<String>)>> {
        self.menu.as_ref().map(|m| {
            m.list
                .items
                .iter()
                .map(|i| (i.name.to_string(), i.key.as_ref().map(|k| k.to_string())))
                .collect()
        })
    }

    /// The balance row `ix` shows: none where the order makes it misleading.
    pub fn shown_balance(&self, ix: usize) -> Option<String> {
        self.row_view(self.paged.get(ix)?).balance
    }

    /// Whether the register (its list) holds the keyboard focus.
    pub fn register_focused(&self, window: &Window) -> bool {
        self.focus.is_focused(window)
    }

    /// Choose the Add form's category, as choosing it does.
    pub fn add_category_for_test(&mut self, value: &str, cx: &mut Context<Self>) {
        if let Some(a) = &mut self.adding {
            a.draft.category = value.to_string();
            a.category_filled = false;
        }
        cx.notify();
    }

    /// Save a row's memo, as its sheet does.
    pub fn annotate_for_test(&mut self, id: &str, memo: &str, cx: &mut Context<Self>) {
        if let Some(t) = self.tx(id)
            && let Some(w) = forms::memo_request(&t, memo)
        {
            self.write(w, t.id, cx);
        }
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

    /// Make the synthetic stand-in a server whose lists sort, or one of the release before.
    pub fn synthetic_sorts(&self, on: bool) {
        if let Some(Backend::Synthetic(s)) = &self.backend
            && let Ok(mut s) = s.lock()
        {
            s.sorts = on;
        }
    }

    /// Make the synthetic stand-in a server of the release before clearing marks on accounts
    /// without a bank feed (server #1665).
    pub fn synthetic_marks_need_a_feed(&self, on: bool) {
        if let Some(Backend::Synthetic(s)) = &self.backend
            && let Ok(mut s) = s.lock()
        {
            s.marks_need_a_feed = on;
        }
    }

    /// How the synthetic stand-in answers a bank text added to a schedule: refused with these
    /// words, and how much later (tests).
    pub fn synthetic_bank_text(
        &self,
        refuse: Option<&str>,
        slow: Option<std::time::Duration>,
    ) -> Vec<(String, String)> {
        let Some(Backend::Synthetic(s)) = &self.backend else {
            return Vec::new();
        };
        let Ok(mut s) = s.lock() else {
            return Vec::new();
        };
        s.refuse_bank_text = refuse.map(String::from);
        s.slow_bank_text = slow;
        s.bank_texts.clone()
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
/// rows from this account within ten days. A transfer has its own authoritative candidate read.
fn paid_candidates_path(t: &Tx, account_path: &str, transfer: bool) -> String {
    if transfer {
        return format!("/expected/{}/candidates", t.id);
    }
    let day = crate::bills::dates::parse(&t.date).unwrap_or(0);
    let start = crate::bills::dates::iso(day - 10);
    let end = crate::bills::dates::iso(day + 10);
    crate::bills::with_query(
        "/transactions",
        &[
            ("account", account_path),
            ("status", "posted"),
            ("status", "pending"),
            ("start", &start),
            ("end", &end),
            ("limit", "25"),
        ],
    )
}

fn paid_candidates(mut response: Value, transfer: bool) -> Result<Vec<Tx>, String> {
    let mut rows = response[if transfer { "rows" } else { "items" }].take();
    if transfer {
        for row in rows.as_array_mut().into_iter().flatten() {
            let Some(id) = row["transaction_id"].as_str().map(String::from) else {
                return Err("The server returned a transfer without a transaction ID.".into());
            };
            row["id"] = Value::String(id);
        }
    }
    let mut rows: Vec<Tx> = serde_json::from_value(rows)
        .map_err(|_| "Could not read nearby transactions.".to_string())?;
    if !transfer {
        rows.retain(|t| {
            t.schedule_id.is_none() && !t.securities_trade && !t.value_change && !t.starting_balance
        });
    }
    Ok(rows)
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

    fn parts(&self) -> Vec<gpui::EntityId> {
        self.investments.iter().map(|i| i.entity_id()).collect()
    }

    fn draws_header(&self) -> bool {
        true
    }

    fn save_view(&self, _window: &Window, cx: &App) -> Option<crate::pages::ViewState> {
        Some(crate::pages::ViewState::new(AccountView {
            filters: self.filters.clone(),
            search: self.search.read(cx).value().to_string(),
            part: self.part,
            row: self.paged.get(self.selected).map(|t| t.id.clone()),
            index: self.selected,
            scroll: self.scroll.0.borrow().base_handle.offset(),
        }))
    }

    fn restore_view(
        &mut self,
        view: crate::pages::ViewState,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(v) = view.take::<AccountView>() else {
            return;
        };
        // The filters first: the search field's change then matches them and reads nothing.
        let (start, end) = (v.filters.start.clone(), v.filters.end.clone());
        self.filters = v.filters;
        self.search
            .update(cx, |s, cx| s.set_value(v.search.clone(), window, cx));
        self.search_timer = None;
        self.set_dates(&start, &end, window, cx);
        self.part = v.part;
        if v.part == Part::Register {
            self.register_asked = true;
        }
        if let (Part::Investments(tab), Some(inv)) = (v.part, &self.investments) {
            inv.update(cx, |p, cx| p.embed(tab, cx));
        }
        if self.filters.order.is_usual() {
            self.pending_reveal = v.row;
        } else {
            self.pending_row = Some(v.index);
        }
        self.pending_scroll = Some(v.scroll);
        self.filters_changed(cx);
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

    fn selection_total(&self) -> Option<Entity<SelectionTotal>> {
        Some(self.total.clone())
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
                self.want_register();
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
            CommandId::ToggleFavorite => self.toggle_favorite(window, cx),
            CommandId::ToggleChart if self.chart.is_some() && !self.payoff_instead => {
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
        if self.extra.is_empty() || self.extra.all {
            return self.row_anchor(self.selected).into_iter().collect();
        }
        self.extra
            .ids
            .iter()
            .filter_map(|id| {
                let ix = self.paged.position(id).unwrap_or(0);
                self.paged.row(id).map(|t| self.anchor_of(t, ix))
            })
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
        self.want_register();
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
        self.want_register();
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
        if entities.iter().any(|(kind, _)| kind == "transaction") {
            self.total.update(cx, |t, cx| t.again(cx));
        }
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

#[cfg(test)]
mod paid_picker_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn mark_paid_enters_a_bill_on_a_loan_with_a_feed_as_pending() {
        assert_eq!(Pay::of(true, true, false), Pay::AsPending);
        let w = Pay::AsPending
            .write("t")
            .expect("it picks no bank transaction");
        assert_eq!(w.path, "/expected/t/settle");
        // Every other account as before.
        assert_eq!(Pay::of(false, true, false), Pay::BankRow);
        assert_eq!(Pay::of(false, false, true), Pay::TransferRow);
        assert_eq!(Pay::of(false, false, false), Pay::AsEntered);
        let w = Pay::AsEntered
            .write("t")
            .expect("it picks no bank transaction");
        assert_eq!(w.path, "/transactions/t/post");
        assert!(Pay::BankRow.write("t").is_none());
    }

    #[test]
    fn mark_paid_uses_the_same_window_and_rows_as_the_web() {
        let t = Tx {
            id: "t".into(),
            date: "2026-01-02".into(),
            ..Tx::default()
        };
        assert_eq!(
            paid_candidates_path(&t, "assets.bank", false),
            "/transactions?account=assets.bank&status=posted&status=pending&start=2025-12-23&end=2026-01-12&limit=25"
        );
        let rows=paid_candidates(json!({"items":[{"id":"z"},{"schedule_id":"s"},{"starting_balance":true},{"securities_trade":true},{"value_change":true},{"id":"a"}]}),false).unwrap();
        assert_eq!(
            rows.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(),
            ["z", "a"]
        );
        assert_eq!(
            paid_candidates_path(&t, "assets.bank", true),
            "/expected/t/candidates"
        );
        let transfer = paid_candidates(
            json!({"rows":[{"transaction_id":"b","amount":"10.0000"}]}),
            true,
        )
        .unwrap();
        assert_eq!(transfer[0].id, "b");
        assert!(paid_candidates(json!({"rows":[{}]}), true).is_err());
    }
}
