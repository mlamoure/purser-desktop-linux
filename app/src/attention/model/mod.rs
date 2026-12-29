//! Needs attention's state, without a window: the reads, what the person has open or decided,
//! the cards the page draws ([`Model::cards`]) and what each action does ([`Model::act`]).
//!
//! The page is a thin GPUI view over this: it runs the [`Effect`]s an action returns (a read, a
//! write, going to another page), feeds the answers back ([`Model::read_done`],
//! [`Model::call_done`]) and draws [`Card`]s. The server owns every rule (which types exist,
//! what counts, which rows may be linked); this module only shows and sends, as the web page
//! does (server main, `pages/NeedsAttention.tsx` and the components it uses).

use super::wire::*;
use super::words::{self, money, plural};
use crate::bills::api::BankTextOffer;
use crate::nav::Route;
use crate::register::recorded::Recorded;
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap, HashSet};

mod actions;
mod competing;
use competing::{Competitor, ConfirmedPair};
mod panels;
pub mod preview;
mod prices;

/// How many suggestion cards a kind reads at a time ("Show 10 more of 14").
pub const PAGE: u32 = 10;

/// A read the page holds.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ReadKey {
    Summary,
    Accounts,
    /// The categories, so a draft's category path reads as its name.
    Categories,
    /// The proposed matches, for a match card's preview of what Confirm match does.
    Proposed,
    Bills,
    Review,
    RulesConfirmed,
    Attached,
    Logins,
    Rules,
    Merges,
    Portfolio,
    Kind(String),
    // Panel reads (REST only, never live).
    Expected(String),
    Candidates(String),
    Competitor(String),
    Evidence(String),
    LinkPreview(bool),
    Posted(String),
}

impl ReadKey {
    /// Whether the page keeps it current through `/live` (the list reads).
    pub fn live(&self) -> bool {
        !matches!(
            self,
            ReadKey::Categories
                | ReadKey::Proposed
                | ReadKey::Expected(_)
                | ReadKey::Candidates(_)
                | ReadKey::Competitor(_)
                | ReadKey::Evidence(_)
                | ReadKey::LinkPreview(_)
                | ReadKey::Posted(_)
        )
    }
}

/// What the page should do.
#[derive(Clone, Debug, PartialEq)]
pub enum Effect {
    /// `GET path?query` (or, with a body, a read sent as `POST`: the link preview); the answer
    /// goes to [`Model::read_done`].
    Get {
        key: ReadKey,
        path: String,
        query: Vec<(String, String)>,
        body: Option<Value>,
    },
    /// A write; its answer goes to [`Model::call_done`] with `then`.
    Call {
        method: &'static str,
        path: String,
        body: Option<Value>,
        then: Then,
    },
    Navigate(Route),
    /// Open the row `id` of the account page `route` (a late bill's name, Enter on it).
    OpenRow(Route, String),
    FeedSettings(Route),
    /// Move the focus to the open panel (it opened) or back to the list (it closed).
    FocusPanel,
    FocusList,
}

/// What a write's answer is for.
#[derive(Clone, Debug, PartialEq)]
pub enum Then {
    RecordPrice {
        key: String,
        symbol: String,
    },
    Bill {
        id: String,
        entry: bool,
        kind: &'static str,
        name: String,
        recurring: bool,
        extra: String,
    },
    Decide {
        id: String,
        kind: String,
        decision: &'static str,
    },
    Undo {
        id: String,
    },
    Pick {
        id: String,
    },
    Pair {
        id: String,
        undo: bool,
    },
    /// `text` was added to the schedule of the offer `key`.
    AlsoMatch {
        key: OfferKey,
        text: String,
    },
    AmountMatch {
        id: String,
        text: String,
    },
    PriceChange {
        id: String,
        text: String,
    },
    Activate {
        id: String,
    },
    SendToReview {
        id: String,
    },
    UndoAttached {
        id: String,
    },
    DismissAll {
        type_key: String,
    },
    DismissOther,
    Bulk {
        ids: Vec<String>,
        index: usize,
        failed: Vec<String>,
    },
    Merge {
        account: String,
        dry_run: bool,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub enum Load<T> {
    Idle,
    Loading,
    Failed(String),
    Ready(T),
}

impl<T> Load<T> {
    pub fn ready(&self) -> Option<&T> {
        match self {
            Load::Ready(t) => Some(t),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sort {
    Oldest,
    Confidence,
    Difference,
}

impl Sort {
    pub const ALL: [Sort; 3] = [Sort::Oldest, Sort::Confidence, Sort::Difference];
    pub fn label(self) -> &'static str {
        match self {
            Sort::Oldest => "Oldest first",
            Sort::Confidence => "Strongest first",
            Sort::Difference => "Largest difference first",
        }
    }
    pub fn param(self) -> &'static str {
        match self {
            Sort::Oldest => "oldest",
            Sort::Confidence => "confidence",
            Sort::Difference => "difference",
        }
    }
}

// ---- what the page draws -------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Normal,
    Muted,
    Warning,
    Success,
    Danger,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub text: String,
    pub tone: Tone,
}

fn line(text: impl Into<String>) -> Line {
    Line {
        text: text.into(),
        tone: Tone::Normal,
    }
}
fn muted(text: impl Into<String>) -> Line {
    Line {
        text: text.into(),
        tone: Tone::Muted,
    }
}
fn warn(text: impl Into<String>) -> Line {
    Line {
        text: text.into(),
        tone: Tone::Warning,
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Table {
    pub headers: Vec<String>,
    pub rows: Vec<Vec<String>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Style {
    Primary,
    Outline,
    Ghost,
    Danger,
    /// Goes somewhere (Show them, Open in register, Details): drawn as a link.
    Link,
}

/// One button.
#[derive(Clone, Debug, PartialEq)]
pub struct Act {
    pub id: ActId,
    pub label: String,
    pub style: Style,
    pub enabled: bool,
    /// The accessible name, when it says more than the label ("Find payment: Electric bill").
    pub name: Option<String>,
    /// A help line (the web's tooltip).
    pub hint: Option<String>,
}

fn act(id: ActId, label: impl Into<String>, style: Style) -> Act {
    Act {
        id,
        label: label.into(),
        style,
        enabled: true,
        name: None,
        hint: None,
    }
}

impl Act {
    fn named(mut self, name: impl Into<String>) -> Act {
        self.name = Some(name.into());
        self
    }
    fn hint(mut self, hint: impl Into<String>) -> Act {
        self.hint = Some(hint.into());
        self
    }
    fn enabled(mut self, on: bool) -> Act {
        self.enabled = on;
        self
    }
}

/// Every action a card or a panel offers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ActId {
    EditSuggestion,
    Selection(Vec<String>),
    RecordPrice(String),
    SavePrice,
    Retry,
    DismissAllAsk,
    ConfirmBulk,
    ComparePair,
    ReviewPairIndividually,
    SelectPair(bool),
    ConfirmPair,
    UndoPair,
    More,
    BillFind,
    BillSettle,
    BillDate,
    BillSkip,
    BillRemind,
    EditSchedule,
    EditEntry,
    OpenRegister,
    FeedSettings(String, String),
    Decide(&'static str, &'static str),
    RejectAsk,
    RejectCancel,
    LinkOpen,
    Undo,
    PickOpen,
    Evidence,
    AmountWithin,
    AmountAny,
    AmountNo,
    PriceUpdate,
    PriceNo,
    Activate,
    LeaveDraft,
    SendToReview,
    UndoAttached,
    OtherSnooze,
    OtherNever,
    OtherRestore,
    MergeReview,
    DismissNotice(String),
    /// Open the Needs attention page on one type (the Overview's See all, Review N, See it).
    OpenType(String),
    /// Go to a page: Show them (the rows on Transactions), Open in register (an account's
    /// rows that need review).
    Go(Route),
    // ---- panels
    PanelCancel,
    PanelRetry,
    PanelLink,
    PanelBack,
    PanelSearchMore,
    PanelSettle,
    PanelChangeDate,
    PanelSkip,
    PanelDismissAll,
    PanelConfirmLink,
    PanelPick,
    PanelPreview,
    PanelMerge,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CardKind {
    /// A type's heading: title, count, help, Dismiss all.
    Heading,
    /// One item of a type.
    Item,
    /// Loading, empty, or a read that failed (with Retry).
    Message,
    /// A link on to the page ("See all 5 late bills"): only its one button is drawn.
    Link,
}

/// What a question about a card is about (the agent seam turns it into an anchor).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AnchorOf {
    Transaction {
        id: String,
        account_id: Option<String>,
    },
    Account {
        id: String,
    },
    Item,
}

/// One focusable entry of the page's list.
#[derive(Clone, Debug, PartialEq)]
pub struct Card {
    pub key: String,
    pub type_key: String,
    pub kind: CardKind,
    pub title: String,
    /// A heading's count badge.
    pub count: Option<u32>,
    /// A heading of a problem type (the warning marker) or a quiet one (lighter).
    pub problem: bool,
    pub quiet: bool,
    /// The level's title above the first quiet type of its level ("Recommendations").
    pub caption: Option<String>,
    pub badges: Vec<(String, Tone)>,
    pub lines: Vec<Line>,
    pub table: Option<Table>,
    /// The lines Confirm match records the bank row with (purser#1573, L119).
    pub recorded: Option<Recorded>,
    pub actions: Vec<Act>,
    /// The bank texts its match offers the schedule (purser#1622).
    pub offers: Vec<OfferView>,
    pub status: Option<String>,
    pub error: Option<String>,
    pub panel: Option<PanelView>,
    pub anchor: AnchorOf,
    /// What Enter opens in the app, if anything.
    pub open: Option<Route>,
    /// The row `open` shows selected and in view (a late bill's occurrence in its register).
    pub open_row: Option<String>,
    /// Drawn as one compact row of facts with its buttons at the end (a late bill, an
    /// account to review), rather than a card.
    pub compact: bool,
}

impl Card {
    fn new(key: String, type_key: &str, kind: CardKind, title: impl Into<String>) -> Card {
        Card {
            key,
            type_key: type_key.to_string(),
            kind,
            title: title.into(),
            count: None,
            problem: false,
            quiet: false,
            caption: None,
            badges: Vec::new(),
            lines: Vec::new(),
            table: None,
            recorded: None,
            actions: Vec::new(),
            offers: Vec::new(),
            status: None,
            error: None,
            panel: None,
            anchor: AnchorOf::Item,
            open: None,
            open_row: None,
            compact: false,
        }
    }

    /// What opening the card does (Enter, its name): its row in the register, or its page.
    pub fn open_effect(self) -> Option<Effect> {
        let route = self.open?;
        Some(match self.open_row {
            Some(row) => Effect::OpenRow(route, row),
            None => Effect::Navigate(route),
        })
    }

    /// What a screen reader hears for the card, and what "Ask about" names.
    pub fn label(&self) -> String {
        let mut parts = vec![self.title.clone()];
        if let Some(n) = self.count {
            parts.push(n.to_string());
        }
        parts.extend(self.badges.iter().map(|(b, _)| b.clone()));
        parts.extend(self.lines.iter().take(2).map(|l| l.text.clone()));
        if let Some(s) = &self.status {
            parts.push(s.clone());
        }
        parts.join(", ")
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Choice {
    pub label: String,
    pub detail: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Check {
    pub label: String,
    pub detail: Vec<String>,
    pub checked: bool,
    pub enabled: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Field {
    pub key: &'static str,
    pub label: String,
    pub value: String,
}

/// An open panel under its card.
#[derive(Clone, Debug, PartialEq)]
pub struct PanelView {
    pub title: String,
    pub lines: Vec<Line>,
    pub table: Option<Table>,
    pub choices_label: String,
    pub choices: Vec<Choice>,
    pub chosen: Option<usize>,
    pub checks: Vec<Check>,
    pub fields: Vec<Field>,
    pub actions: Vec<Act>,
    pub error: Option<String>,
    pub busy: Option<String>,
}

impl PanelView {
    fn new(title: impl Into<String>) -> PanelView {
        PanelView {
            title: title.into(),
            lines: Vec::new(),
            table: None,
            choices_label: String::new(),
            choices: Vec::new(),
            chosen: None,
            checks: Vec::new(),
            fields: Vec::new(),
            actions: Vec::new(),
            error: None,
            busy: None,
        }
    }
}

// ---- state --------------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BillPanel {
    Find,
    Settle,
    Date,
    Skip,
}

// One panel is open at a time and it is not copied in a loop: the size difference between the
// bill panel and the others does not matter.
#[allow(clippy::large_enum_variant)]
#[derive(Clone, Debug, PartialEq)]
pub enum Panel {
    Price {
        key: String,
        symbol: String,
        date: String,
        close: String,
    },
    Bill {
        id: String,
        entry: bool,
        which: BillPanel,
        detail: Load<Expected>,
        candidates: Load<Candidates>,
        days: Option<i64>,
        /// The candidate the arrows are on, and the one picked to compare.
        cursor: usize,
        picked: Option<usize>,
        amount: String,
        date: String,
        /// Date choices: Today, Tomorrow, In one week, Choose date.
        choice: usize,
        own: String,
        problem: Option<String>,
    },
    DismissAll {
        type_key: String,
        count: u32,
    },
    Link {
        id: String,
        label: &'static str,
        preview: Load<LinkPreview>,
        counted: Load<LinkPreview>,
        checked: Option<bool>,
        earlier: bool,
    },
    Pick {
        id: String,
        rows: Load<Vec<PostedRow>>,
        cursor: usize,
    },
    Evidence {
        id: String,
        detail: Load<Suggestion>,
    },
    Merge {
        account: String,
        combination: usize,
        entries: Vec<bool>,
        rows: Vec<bool>,
        cursor: usize,
        preview: Option<MergeOut>,
        preview_key: String,
        link: Option<(Load<LinkPreview>, Option<bool>)>,
    },
}

impl Panel {
    /// The card it sits under.
    pub fn card_key(&self) -> String {
        match self {
            Panel::Bill { id, entry, .. } => format!("{}:{id}", if *entry { "e" } else { "b" }),
            Panel::Price { key, .. } => key.clone(),
            Panel::DismissAll { type_key, .. } => format!("h:{type_key}"),
            Panel::Link { id, .. } | Panel::Pick { id, .. } | Panel::Evidence { id, .. } => {
                format!("s:{id}")
            }
            Panel::Merge {
                account,
                combination,
                ..
            } => format!("m:{account}:{combination}"),
        }
    }
}

/// What happened to a suggestion card that stays on the page.
#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    Confirmed {
        offer: Option<AmountMatchOffer>,
        price: Option<PriceChangeOffer>,
        offer_text: Option<String>,
        price_text: Option<String>,
        offer_done: bool,
        price_done: bool,
    },
    NotThis,
    Picked,
    RuleCreated {
        rule_id: String,
        projected: u32,
    },
}

/// Which offer: where it is shown, its schedule and the occurrence that was matched.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct OfferKey {
    /// A card's key, or the id of the notice above the list.
    pub host: String,
    pub schedule: String,
    /// "" when the match's answer does not say it.
    pub expected: String,
}

/// A bank text a match by hand offers its schedule, and where it is shown.
#[derive(Clone, Debug)]
struct HeldOffer {
    key: OfferKey,
    offer: BankTextOffer,
    busy: bool,
    error: Option<String>,
    /// The text that was added.
    added: Option<String>,
}

/// "Also match this bank text next time" as a card shows it: the text in a field, with Add
/// ([`Model::also_match`]).
#[derive(Clone, Debug, PartialEq)]
pub struct OfferView {
    pub key: OfferKey,
    pub offer: BankTextOffer,
    /// It stands outside its schedule's own card, so its label names the schedule.
    pub named: bool,
    pub busy: bool,
    pub error: Option<String>,
}

/// The page's state.
pub struct Model {
    pub account: String,
    pub sort: Sort,
    pub selected: Option<String>,
    pub summary: Load<Summary>,
    pub accounts: Load<Vec<AccountRef>>,
    pub categories: Load<Vec<CategoryRef>>,
    pub proposed: Load<Vec<ProposedMatch>>,
    pub bills: Load<Vec<Bill>>,
    pub review: Load<ReviewSummary>,
    pub confirmed: Load<Vec<RuleConfirmed>>,
    pub attached: Load<Vec<Attached>>,
    pub logins: Load<Vec<Connection>>,
    pub rules: Load<Vec<Rule>>,
    portfolio: Load<prices::Portfolio>,
    pub merges: Load<Vec<SplitEntries>>,
    /// Suggestion cards per kind, and how many the kind reads.
    pub kinds: BTreeMap<String, (Load<Vec<Suggestion>>, u32)>,
    /// Types shown once for this account stay (a decided card keeps its Undo).
    kept_types: Vec<String>,
    /// Kinds shown once stay.
    seen_kinds: HashSet<String>,
    /// Decided match and rule cards kept on the page, by kind.
    kept_cards: BTreeMap<String, Vec<Suggestion>>,
    pub outcomes: HashMap<String, Outcome>,
    competitors: HashMap<String, Competitor>,
    pair_choices: HashMap<String, Option<bool>>,
    individual_matches: HashSet<String>,
    pending_pairs: HashMap<String, (Suggestion, Competitor, bool)>,
    confirmed_pairs: BTreeMap<String, ConfirmedPair>,
    rejecting: HashSet<String>,
    pub panel: Option<Panel>,
    /// What the list's actions did, above the list, per type: (type, id, text).
    pub notices: Vec<(String, String, String)>,
    /// The bank texts the matches made here offer (purser#1622).
    bank_texts: Vec<HeldOffer>,
    /// A card's last error, by card key.
    pub errors: HashMap<String, String>,
    /// Card keys with a write in flight.
    pub busy: HashSet<String>,
    dismissed: HashMap<String, u32>,
    other_done: Option<DismissOut>,
    /// The ledger day, from the last expected row read (date choices count from it).
    pub today: Option<String>,
}

impl Default for Model {
    fn default() -> Self {
        Model::new()
    }
}

/// How each type's items are drawn (`bodyOf`).
pub fn body_of(t: &AttentionType) -> &'static str {
    match t.key.as_str() {
        "late_bills" => "late_bills",
        "confirmed_automatically" => "auto_confirmed",
        "unmatched_entries" => "unmatched_entries",
        "uncategorized" => "uncategorized",
        "reconciliation_adjustments" => "reconciliation_adjustments",
        "bank_connections" => "bank_connections",
        "rules_to_closed_accounts" => "rules_to_closed_accounts",
        "stale_prices" => "stale_prices",
        "split_entries" => "split_entries",
        "uncategorized_other" => "uncategorized_other",
        _ if t
            .kinds
            .iter()
            .any(|k| CARD_KINDS.contains(&k.kind.as_str())) =>
        {
            "suggestions"
        }
        _ => "none",
    }
}

/// The suggestion kinds the page draws; a kind a newer server adds still shows its type.
pub const CARD_KINDS: [&str; 7] = [
    "match",
    "transfer_pair",
    "split",
    "schedule",
    "trade_rule",
    "sign_change",
    "split_backing",
];

/// An answer the page could not read, as a sentence (the web's words for it); the decoder's
/// own text goes to the log.
fn unreadable(e: &serde_json::Error) -> String {
    log::warn!("attention answer did not read: {e}");
    "Purser could not read the server's answer. Try again; if it keeps happening, copy the \
     logs for a bug report."
        .into()
}

fn q(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
    pairs
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

impl Model {
    pub fn new() -> Model {
        Model {
            account: String::new(),
            sort: Sort::Oldest,
            selected: None,
            summary: Load::Idle,
            accounts: Load::Idle,
            categories: Load::Idle,
            proposed: Load::Idle,
            bills: Load::Idle,
            review: Load::Idle,
            confirmed: Load::Idle,
            attached: Load::Idle,
            logins: Load::Idle,
            rules: Load::Idle,
            portfolio: Load::Idle,
            merges: Load::Idle,
            kinds: BTreeMap::new(),
            kept_types: Vec::new(),
            seen_kinds: HashSet::new(),
            kept_cards: BTreeMap::new(),
            outcomes: HashMap::new(),
            competitors: HashMap::new(),
            pair_choices: HashMap::new(),
            individual_matches: HashSet::new(),
            pending_pairs: HashMap::new(),
            confirmed_pairs: BTreeMap::new(),
            rejecting: HashSet::new(),
            panel: None,
            notices: Vec::new(),
            bank_texts: Vec::new(),
            errors: HashMap::new(),
            busy: HashSet::new(),
            dismissed: HashMap::new(),
            other_done: None,
            today: None,
        }
    }

    // ---- reads ------------------------------------------------------------------------------

    /// The path and query of a read.
    pub fn request(&self, key: &ReadKey) -> (String, Vec<(String, String)>) {
        let account: Vec<(String, String)> = if self.account.is_empty() {
            Vec::new()
        } else {
            q(&[("account", &self.account)])
        };
        match key {
            ReadKey::Summary => ("/attention/summary".into(), account),
            ReadKey::Accounts => (
                "/accounts".into(),
                q(&[("include_hidden", "true"), ("include_closed", "true")]),
            ),
            ReadKey::Categories => ("/categories".into(), Vec::new()),
            ReadKey::Proposed => ("/matching/proposed".into(), Vec::new()),
            ReadKey::Bills => (
                "/matching/unmatched".into(),
                q(&[("direction", "expected")]),
            ),
            ReadKey::Review => ("/transactions/review-summary".into(), Vec::new()),
            ReadKey::RulesConfirmed => ("/matching/auto-confirmed".into(), account),
            ReadKey::Attached => ("/suggestions/attached-automatically".into(), account),
            ReadKey::Logins => ("/connections/inventory".into(), Vec::new()),
            ReadKey::Rules => ("/rules".into(), Vec::new()),
            ReadKey::Portfolio => ("/holdings/portfolio".into(), vec![]),
            ReadKey::Merges => ("/merges".into(), account),
            ReadKey::Kind(kind) => {
                let limit = self
                    .kinds
                    .get(kind)
                    .map(|(_, n)| *n)
                    .unwrap_or(PAGE)
                    .to_string();
                let mut v = q(&[
                    ("kind", kind),
                    ("limit", &limit),
                    ("offset", "0"),
                    ("sort", self.sort.param()),
                ]);
                v.extend(account);
                ("/suggestions".into(), v)
            }
            ReadKey::Competitor(id) => (format!("/matching/competing-proposal/{id}"), Vec::new()),
            ReadKey::Expected(id) => (format!("/expected/{id}"), Vec::new()),
            ReadKey::Candidates(id) => {
                let days = match &self.panel {
                    Some(Panel::Bill { days: Some(d), .. }) => q(&[("days", &d.to_string())]),
                    _ => Vec::new(),
                };
                (format!("/expected/{id}/candidates"), days)
            }
            ReadKey::Evidence(id) => (format!("/suggestions/{id}"), Vec::new()),
            ReadKey::LinkPreview(_) => ("/matching/link-preview".into(), Vec::new()),
            ReadKey::Posted(id) => {
                let card = self.find_suggestion(id);
                let account = card
                    .and_then(|s| s.draft_str("account"))
                    .unwrap_or_default()
                    .to_string();
                let around = card
                    .and_then(|s| s.draft_str("expected_date"))
                    .unwrap_or_default()
                    .to_string();
                (
                    "/transactions".into(),
                    q(&[
                        ("account", &account),
                        ("status", "posted"),
                        ("status", "pending"),
                        ("start", &words::add_days(&around, -10)),
                        ("end", &words::add_days(&around, 10)),
                        ("limit", "25"),
                    ]),
                )
            }
        }
    }

    fn get(&self, key: ReadKey) -> Effect {
        let (path, query) = self.request(&key);
        Effect::Get {
            key,
            path,
            query,
            body: None,
        }
    }

    /// The types shown: the selected one, or every type with something in it (and those shown
    /// before for this account).
    pub fn shown(&self) -> Vec<&AttentionType> {
        let Some(s) = self.summary.ready() else {
            return Vec::new();
        };
        if let Some(sel) = &self.selected {
            // A whole level (the Overview's Recommendations tab) shows no type's items.
            if sel.starts_with("level:") {
                return Vec::new();
            }
            if let Some(t) = s.types.iter().find(|t| &t.key == sel) {
                return vec![t];
            }
        }
        s.types
            .iter()
            .filter(|t| t.count > 0 || self.kept_types.contains(&t.key))
            .collect()
    }

    /// The suggestion kinds a type draws, those with cards or seen before.
    fn kinds_of<'a>(&self, t: &'a AttentionType) -> Vec<&'a KindCount> {
        t.kinds
            .iter()
            .filter(|k| CARD_KINDS.contains(&k.kind.as_str()))
            .filter(|k| k.count > 0 || self.seen_kinds.contains(&k.kind))
            .collect()
    }

    /// The list reads the shown types need (what the page subscribes to).
    pub fn wanted(&self) -> Vec<ReadKey> {
        let mut out = vec![ReadKey::Summary, ReadKey::Accounts];
        for t in self.shown() {
            let more: Vec<ReadKey> = match body_of(t) {
                "late_bills" | "unmatched_entries" => vec![ReadKey::Bills],
                "uncategorized" | "reconciliation_adjustments" | "uncategorized_other" => {
                    vec![ReadKey::Review]
                }
                "auto_confirmed" => vec![ReadKey::RulesConfirmed, ReadKey::Attached],
                "bank_connections" => vec![ReadKey::Logins],
                "rules_to_closed_accounts" => vec![ReadKey::Rules],
                "stale_prices" => vec![ReadKey::Portfolio],
                "split_entries" => vec![ReadKey::Merges],
                "suggestions" => {
                    let kinds = self.kinds_of(t);
                    let preview = kinds.iter().any(|k| k.kind == "match");
                    kinds
                        .into_iter()
                        .map(|k| ReadKey::Kind(k.kind.clone()))
                        .chain(preview.then_some(ReadKey::Proposed))
                        .collect()
                }
                _ => Vec::new(),
            };
            for k in more {
                if !out.contains(&k) {
                    out.push(k);
                }
            }
        }
        out
    }

    /// Start: read the summary, the accounts and the categories (a draft names accounts and
    /// categories by their ledger paths; the cards show their names).
    pub fn start(&mut self) -> Vec<Effect> {
        self.summary = Load::Loading;
        self.accounts = Load::Loading;
        self.categories = Load::Loading;
        vec![
            self.get(ReadKey::Summary),
            self.get(ReadKey::Accounts),
            self.get(ReadKey::Categories),
        ]
    }

    /// The reads the shown types need that are not loaded or loading yet.
    pub fn missing(&mut self) -> Vec<Effect> {
        let mut out = Vec::new();
        for key in self.wanted() {
            let idle = match &key {
                ReadKey::Bills => matches!(self.bills, Load::Idle),
                ReadKey::Review => matches!(self.review, Load::Idle),
                ReadKey::RulesConfirmed => matches!(self.confirmed, Load::Idle),
                ReadKey::Attached => matches!(self.attached, Load::Idle),
                ReadKey::Logins => matches!(self.logins, Load::Idle),
                ReadKey::Rules => matches!(self.rules, Load::Idle),
                ReadKey::Portfolio => matches!(self.portfolio, Load::Idle),
                ReadKey::Merges => matches!(self.merges, Load::Idle),
                ReadKey::Proposed => matches!(self.proposed, Load::Idle),
                ReadKey::Kind(k) => self
                    .kinds
                    .get(k)
                    .is_none_or(|(l, _)| matches!(l, Load::Idle)),
                _ => false,
            };
            if idle {
                self.set_loading(&key);
                out.push(self.get(key));
            }
        }
        out
    }

    fn set_loading(&mut self, key: &ReadKey) {
        match key {
            ReadKey::Summary => self.summary = Load::Loading,
            ReadKey::Accounts => self.accounts = Load::Loading,
            ReadKey::Categories => self.categories = Load::Loading,
            ReadKey::Proposed => self.proposed = Load::Loading,
            ReadKey::Bills => self.bills = Load::Loading,
            ReadKey::Review => self.review = Load::Loading,
            ReadKey::RulesConfirmed => self.confirmed = Load::Loading,
            ReadKey::Attached => self.attached = Load::Loading,
            ReadKey::Logins => self.logins = Load::Loading,
            ReadKey::Rules => self.rules = Load::Loading,
            ReadKey::Portfolio => self.portfolio = Load::Loading,
            ReadKey::Merges => self.merges = Load::Loading,
            ReadKey::Kind(k) => {
                let e = self.kinds.entry(k.clone()).or_insert((Load::Idle, PAGE));
                // Keep showing the cards while a page more loads.
                if !matches!(e.0, Load::Ready(_)) {
                    e.0 = Load::Loading;
                }
            }
            _ => {}
        }
    }

    /// Every list read again (after a write, Sync, Retry).
    pub fn refresh_all(&mut self) -> Vec<Effect> {
        let keys = self.wanted();
        keys.into_iter()
            .map(|k| {
                if !matches!(self.load_state(&k), Some(true)) {
                    self.set_loading(&k);
                }
                self.get(k)
            })
            .collect()
    }

    /// Whether a list read holds an answer (`Some(true)`), and `None` for panel reads.
    fn load_state(&self, key: &ReadKey) -> Option<bool> {
        Some(match key {
            ReadKey::Summary => self.summary.ready().is_some(),
            ReadKey::Accounts => self.accounts.ready().is_some(),
            ReadKey::Bills => self.bills.ready().is_some(),
            ReadKey::Review => self.review.ready().is_some(),
            ReadKey::RulesConfirmed => self.confirmed.ready().is_some(),
            ReadKey::Attached => self.attached.ready().is_some(),
            ReadKey::Logins => self.logins.ready().is_some(),
            ReadKey::Rules => self.rules.ready().is_some(),
            ReadKey::Portfolio => self.portfolio.ready().is_some(),
            ReadKey::Merges => self.merges.ready().is_some(),
            ReadKey::Proposed => self.proposed.ready().is_some(),
            ReadKey::Kind(k) => self.kinds.get(k).is_some_and(|(l, _)| l.ready().is_some()),
            _ => return None,
        })
    }

    /// An answer to a read: the body, or why it failed. Returns the reads it makes necessary.
    pub fn read_done(&mut self, key: &ReadKey, result: Result<Value, String>) -> Vec<Effect> {
        fn parse<T: for<'de> serde::Deserialize<'de>>(r: Result<Value, String>) -> Load<T> {
            match r {
                Ok(v) => {
                    let v = match v {
                        Value::Object(ref o) if o.contains_key("items") => {
                            o.get("items").cloned().unwrap_or(Value::Null)
                        }
                        v => v,
                    };
                    match serde_json::from_value(v) {
                        Ok(t) => Load::Ready(t),
                        Err(e) => Load::Failed(unreadable(&e)),
                    }
                }
                Err(e) => Load::Failed(e),
            }
        }
        // A failed live answer keeps what was shown; only a first read shows its error.
        let keep = |had: bool, r: &Result<Value, String>| had && r.is_err();
        match key {
            ReadKey::Summary => {
                if keep(self.summary.ready().is_some(), &result) {
                    return Vec::new();
                }
                let summary = match result {
                    Ok(v) => match serde_json::from_value::<Summary>(v) {
                        Ok(s) => Load::Ready(s),
                        Err(e) => Load::Failed(unreadable(&e)),
                    },
                    Err(e) => Load::Failed(e),
                };
                self.summary = summary;
                if let Some(s) = self.summary.ready() {
                    let live: Vec<String> = s
                        .types
                        .iter()
                        .filter(|t| t.count > 0)
                        .map(|t| t.key.clone())
                        .collect();
                    for k in live {
                        if !self.kept_types.contains(&k) {
                            self.kept_types.push(k);
                        }
                    }
                    let kinds: Vec<String> = s
                        .types
                        .iter()
                        .flat_map(|t| t.kinds.iter())
                        .filter(|k| k.count > 0)
                        .map(|k| k.kind.clone())
                        .collect();
                    self.seen_kinds.extend(kinds);
                    // A selected type no longer named shows All.
                    if let Some(sel) = &self.selected
                        && !sel.starts_with("level:")
                        && !s.types.iter().any(|t| &t.key == sel)
                    {
                        self.selected = None;
                    }
                }
                self.missing()
            }
            ReadKey::Accounts => {
                if !keep(self.accounts.ready().is_some(), &result) {
                    self.accounts = parse(result);
                }
                Vec::new()
            }
            ReadKey::Categories => {
                if !keep(self.categories.ready().is_some(), &result) {
                    self.categories = parse(result);
                }
                Vec::new()
            }
            ReadKey::Proposed => {
                if !keep(self.proposed.ready().is_some(), &result) {
                    self.proposed = parse(result);
                }
                Vec::new()
            }
            ReadKey::Bills => {
                if !keep(self.bills.ready().is_some(), &result) {
                    self.bills = parse(result);
                }
                Vec::new()
            }
            ReadKey::Review => {
                if !keep(self.review.ready().is_some(), &result) {
                    self.review = parse(result);
                }
                Vec::new()
            }
            ReadKey::RulesConfirmed => {
                if !keep(self.confirmed.ready().is_some(), &result) {
                    self.confirmed = parse(result);
                }
                Vec::new()
            }
            ReadKey::Attached => {
                if !keep(self.attached.ready().is_some(), &result) {
                    self.attached = parse(result);
                }
                Vec::new()
            }
            ReadKey::Logins => {
                if !keep(self.logins.ready().is_some(), &result) {
                    self.logins = parse(result);
                }
                Vec::new()
            }
            ReadKey::Rules => {
                if !keep(self.rules.ready().is_some(), &result) {
                    self.rules = parse(result);
                }
                Vec::new()
            }
            ReadKey::Portfolio => {
                if !keep(self.portfolio.ready().is_some(), &result) {
                    self.portfolio = parse(result);
                }
                Vec::new()
            }
            ReadKey::Merges => {
                if !keep(self.merges.ready().is_some(), &result) {
                    self.merges = parse(result);
                }
                Vec::new()
            }
            ReadKey::Kind(kind) => {
                let e = self.kinds.entry(kind.clone()).or_insert((Load::Idle, PAGE));
                if !(e.0.ready().is_some() && result.is_err()) {
                    e.0 = parse(result);
                }
                if kind == "match" {
                    let suggestions = e.0.ready().cloned().unwrap_or_default();
                    self.competing_reads(&suggestions)
                } else {
                    Vec::new()
                }
            }
            ReadKey::Competitor(id) => {
                self.competitor_done(id, result);
                Vec::new()
            }
            ReadKey::Expected(id) => self.expected_done(id, result),
            ReadKey::Candidates(id) => {
                if let Some(Panel::Bill {
                    id: pid,
                    candidates,
                    ..
                }) = &mut self.panel
                    && pid == id
                {
                    *candidates = parse(result);
                }
                Vec::new()
            }
            ReadKey::Evidence(id) => {
                if let Some(Panel::Evidence { id: pid, detail }) = &mut self.panel
                    && pid == id
                {
                    *detail = parse(result);
                }
                Vec::new()
            }
            ReadKey::LinkPreview(counts) => {
                match &mut self.panel {
                    Some(Panel::Link {
                        preview, counted, ..
                    }) => {
                        if *counts {
                            *counted = parse(result);
                        } else {
                            *preview = parse(result);
                        }
                    }
                    Some(Panel::Merge {
                        link: Some((preview, _)),
                        ..
                    }) => *preview = parse(result),
                    _ => {}
                }
                Vec::new()
            }
            ReadKey::Posted(id) => {
                if let Some(Panel::Pick { id: pid, rows, .. }) = &mut self.panel
                    && pid == id
                {
                    let mut parsed: Load<Vec<PostedRow>> = parse(result);
                    // A trade's cash never settles a bill, so it is never offered.
                    if let Load::Ready(v) = &mut parsed {
                        v.retain(|r| {
                            r.schedule_id.is_none()
                                && r.securities_trade != Some(true)
                                && r.value_change != Some(true)
                                && r.starting_balance != Some(true)
                        });
                    }
                    *rows = parsed;
                }
                Vec::new()
            }
        }
    }

    fn expected_done(&mut self, id: &str, result: Result<Value, String>) -> Vec<Effect> {
        let Some(Panel::Bill {
            id: pid,
            which,
            detail,
            amount,
            date,
            entry,
            ..
        }) = &mut self.panel
        else {
            return Vec::new();
        };
        if pid != id {
            return Vec::new();
        }
        let parsed = match result {
            Ok(v) => serde_json::from_value::<Expected>(v).map_err(|e| unreadable(&e)),
            Err(e) => Err(e),
        };
        match parsed {
            Err(e) => {
                *detail = Load::Failed(e);
                Vec::new()
            }
            Ok(x) => {
                let open = if *which == BillPanel::Find {
                    x.can_match
                } else {
                    x.open
                };
                if !open {
                    // Settled by something else meanwhile: say what, and read the lists again.
                    let entry = *entry;
                    let name = self.bill_name_of(id, entry);
                    let text = words::settled_text(&name, x.resolution.as_ref());
                    self.panel = None;
                    self.notice(
                        if entry {
                            "unmatched_entries"
                        } else {
                            "late_bills"
                        },
                        id,
                        text,
                    );
                    let mut out = vec![Effect::FocusList];
                    out.extend(self.refresh_all());
                    return out;
                }
                self.today = Some(x.ledger_today.clone());
                *amount = words::magnitude(x.amount.as_deref());
                *date = x.date.clone();
                let find = *which == BillPanel::Find;
                *detail = Load::Ready(x);
                if find {
                    if let Some(Panel::Bill { candidates, .. }) = &mut self.panel {
                        *candidates = Load::Loading;
                    }
                    return vec![self.get(ReadKey::Candidates(id.to_string()))];
                }
                Vec::new()
            }
        }
    }

    fn bill_name_of(&self, id: &str, entry: bool) -> String {
        self.bills
            .ready()
            .and_then(|b| b.iter().find(|b| b.transaction_id == id))
            .map(|b| words::bill_name(b, entry))
            .unwrap_or_else(|| if entry { "Entry" } else { "Expected payment" }.into())
    }

    fn bill(&self, id: &str) -> Option<&Bill> {
        self.bills
            .ready()
            .and_then(|b| b.iter().find(|b| b.transaction_id == id))
    }

    fn notice(&mut self, type_key: &str, id: &str, text: String) {
        self.notices.retain(|(_, i, _)| i != id);
        self.bank_texts.retain(|h| h.key.host != id);
        self.notices
            .push((type_key.to_string(), id.to_string(), text));
    }

    /// Keep the bank text a match's answer offers the schedule called `name`, to show under
    /// `host`.
    fn keep_offer(&mut self, host: &str, name: &str, answer: &Value) {
        if let Some(offer) = BankTextOffer::of(answer, name) {
            let key = OfferKey {
                host: host.to_string(),
                schedule: offer.schedule_id.clone(),
                expected: offer.expected_id.clone(),
            };
            self.bank_texts.retain(|h| h.key != key);
            self.bank_texts.push(HeldOffer {
                key,
                offer,
                busy: false,
                error: None,
                added: None,
            });
        }
    }

    /// The bank texts offered under `host`: each in its field, or what was added. `named`: `c`
    /// is not one schedule's own card.
    fn offer_bank_text(&self, host: &str, named: bool, c: &mut Card) {
        for h in self.bank_texts.iter().filter(|h| h.key.host == host) {
            match &h.added {
                Some(text) => c.lines.push(muted(h.offer.added(text))),
                None => c.offers.push(OfferView {
                    key: h.key.clone(),
                    offer: h.offer.clone(),
                    named,
                    busy: h.busy,
                    error: h.error.clone(),
                }),
            }
        }
    }

    /// What a match suggestion's schedule is called; "" once its card is gone.
    fn match_name(&self, id: &str) -> String {
        self.find_suggestion(id)
            .and_then(|s| s.draft_str("label"))
            .unwrap_or_default()
            .to_string()
    }

    pub fn find_suggestion(&self, id: &str) -> Option<&Suggestion> {
        self.kinds
            .values()
            .filter_map(|(l, _)| l.ready())
            .flatten()
            .chain(self.kept_cards.values().flatten())
            .find(|s| s.id == id)
    }

    // ---- filters ------------------------------------------------------------------------------

    /// Choose the Account filter ("" for all accounts): the summary and the account's reads
    /// again.
    pub fn set_account(&mut self, account: String) -> Vec<Effect> {
        if account == self.account {
            return Vec::new();
        }
        self.account = account;
        self.kept_types.clear();
        self.kept_cards.clear();
        self.outcomes.clear();
        self.competitors.clear();
        self.pair_choices.clear();
        self.individual_matches.clear();
        self.pending_pairs.clear();
        self.confirmed_pairs.clear();
        self.panel = None;
        for k in self.kinds.values_mut() {
            k.0 = Load::Idle;
            k.1 = PAGE;
        }
        self.confirmed = Load::Idle;
        self.attached = Load::Idle;
        self.merges = Load::Idle;
        let mut out = vec![self.get(ReadKey::Summary)];
        out.extend(self.missing());
        out
    }

    pub fn set_sort(&mut self, sort: Sort) -> Vec<Effect> {
        if sort == self.sort {
            return Vec::new();
        }
        self.sort = sort;
        let kinds: Vec<String> = self.kinds.keys().cloned().collect();
        kinds
            .into_iter()
            .map(|k| {
                if let Some(e) = self.kinds.get_mut(&k) {
                    e.1 = PAGE;
                }
                self.get(ReadKey::Kind(k))
            })
            .collect()
    }

    /// A type chip: `None` is All.
    pub fn select_type(&mut self, key: Option<String>) -> Vec<Effect> {
        self.selected = key;
        self.missing()
    }

    /// Whether the Suggestion order select is shown (a shown type holds suggestion cards).
    pub fn sorts(&self) -> bool {
        self.shown().iter().any(|t| body_of(t) == "suggestions")
    }

    /// The chips: (key, title, count shown, quiet, problem, pressed). `None` key is All.
    pub fn chips(&self) -> Vec<Chip> {
        let Some(s) = self.summary.ready() else {
            return Vec::new();
        };
        let visible: Vec<&AttentionType> = s
            .types
            .iter()
            .filter(|t| t.count > 0 || self.selected.as_deref() == Some(&t.key))
            .collect();
        let mut out = vec![Chip {
            key: None,
            title: "All".into(),
            count: Some(s.counted),
            level: None,
            problem: false,
            quiet: false,
            pressed: self.selected.is_none(),
        }];
        let level_title = |k: &str| {
            s.levels
                .iter()
                .find(|l| l.key == k)
                .map(|l| l.title.clone())
        };
        let chip = |t: &AttentionType, first: bool| {
            let quiet = words::is_quiet(&t.level);
            let n = if quiet { t.count } else { t.counted };
            Chip {
                key: Some(t.key.clone()),
                title: t.title.clone(),
                count: (n > 0).then_some(n),
                level: if quiet && first {
                    level_title(&t.level)
                } else {
                    None
                },
                problem: t.level == "problem",
                quiet,
                pressed: self.selected.as_deref() == Some(&t.key),
            }
        };
        out.extend(
            visible
                .iter()
                .filter(|t| !words::is_quiet(&t.level))
                .map(|t| chip(t, false)),
        );
        for level in ["recommended", "done"] {
            let row: Vec<&&AttentionType> = visible.iter().filter(|t| t.level == level).collect();
            out.extend(row.iter().enumerate().map(|(i, t)| chip(t, i == 0)));
        }
        out
    }

    /// The level title a problem's heading is read with ("Problems").
    fn problems_title(&self) -> String {
        self.summary
            .ready()
            .and_then(|s| s.levels.iter().find(|l| l.key == "problem"))
            .map(|l| l.title.clone())
            .unwrap_or_else(|| "Problems".into())
    }

    /// The line above the types when nothing counts.
    pub fn clear_line(&self) -> Option<&'static str> {
        if self.selected.is_some() {
            return None;
        }
        self.summary.ready().and_then(words::clear_line)
    }
}

/// One type chip.
#[derive(Clone, Debug, PartialEq)]
pub struct Chip {
    pub key: Option<String>,
    pub title: String,
    pub count: Option<u32>,
    /// The level's title before the first chip of a quiet level's row.
    pub level: Option<String>,
    pub problem: bool,
    pub quiet: bool,
    pub pressed: bool,
}

// ---- the cards ---------------------------------------------------------------------------------

impl Model {
    /// Every card the page shows, in order: each shown type's heading, then its items.
    pub fn cards(&self) -> Vec<Card> {
        let mut out = Vec::new();
        let Some(summary) = self.summary.ready() else {
            return out;
        };
        let shown = self.shown();
        let mut last_level: Option<&str> = None;
        for t in shown {
            let mut h = Card::new(format!("h:{}", t.key), &t.key, CardKind::Heading, &t.title);
            h.count = Some(t.count);
            h.problem = t.level == "problem";
            h.quiet = words::is_quiet(&t.level);
            if self.selected.is_none() && h.quiet && last_level != Some(t.level.as_str()) {
                h.caption = summary
                    .levels
                    .iter()
                    .find(|l| l.key == t.level)
                    .map(|l| l.title.clone());
            }
            last_level = Some(t.level.as_str());
            if h.problem {
                h.badges.push((self.problems_title(), Tone::Warning));
            }
            h.lines.push(muted(&t.help));
            if body_of(t) == "uncategorized" {
                h.lines.push(line(format!(
                    "{} in the last {} days · {} in all",
                    t.counted, summary.uncategorized_days, t.count
                )));
            }
            // Dismiss all on the two Recommendations types the server dismisses whole.
            if words::dismiss_all_prompt(&t.key, t.count).is_some() {
                if t.count > 0 {
                    h.actions.push(
                        act(ActId::DismissAllAsk, "Dismiss all", Style::Outline)
                            .named(format!("Dismiss all: {}", t.title))
                            .enabled(!self.busy.contains(&h.key)),
                    );
                } else if let Some(n) = self.dismissed.get(&t.key) {
                    h.status = Some(format!("Dismissed {n}."));
                }
            }
            if let Some(Panel::DismissAll { type_key, count }) = &self.panel
                && type_key == &t.key
            {
                let mut p = PanelView::new(format!("Dismiss all: {}", t.title));
                p.lines.push(line(
                    words::dismiss_all_prompt(&t.key, *count).unwrap_or_default(),
                ));
                p.actions = vec![
                    act(ActId::PanelDismissAll, "Dismiss all", Style::Danger)
                        .enabled(!self.busy.contains(&h.key)),
                    act(ActId::PanelCancel, "Cancel", Style::Ghost),
                ];
                h.panel = Some(p);
            }
            h.error = self.errors.get(&h.key).cloned();
            let mut body = self.body(t);
            // Bulk confirm on Confirm matches.
            if let Some(n) = self.bulk_ids(t).map(|v| v.len())
                && n > 1
            {
                h.actions.push(
                    act(
                        ActId::ConfirmBulk,
                        format!("Confirm {n} with small differences"),
                        Style::Outline,
                    )
                    .enabled(!self.busy.contains(&h.key)),
                );
            }
            // What the list's actions did, under the heading.
            for (ty, id, text) in &self.notices {
                if ty == &t.key {
                    h.actions.push(
                        act(ActId::DismissNotice(id.clone()), "Dismiss", Style::Ghost)
                            .named(format!("Dismiss: {text}")),
                    );
                    h.lines.push(Line {
                        text: text.clone(),
                        tone: Tone::Success,
                    });
                    self.offer_bank_text(id, true, &mut h);
                }
            }
            out.push(h);
            if body.is_empty() {
                let mut m = Card::new(
                    format!("x:{}", t.key),
                    &t.key,
                    CardKind::Message,
                    "Nothing here now.",
                );
                m.anchor = AnchorOf::Item;
                body.push(m);
            }
            out.extend(body);
        }
        out
    }

    /// A message card: loading, or the read's error with Retry.
    fn message<T>(&self, t: &AttentionType, load: &Load<T>, what: &str) -> Option<Card> {
        let key = format!("x:{}", t.key);
        match load {
            Load::Ready(_) => None,
            Load::Failed(e) => {
                let mut c = Card::new(
                    key,
                    &t.key,
                    CardKind::Message,
                    format!("Could not load {what}: {e}"),
                );
                c.actions.push(act(ActId::Retry, "Retry", Style::Outline));
                Some(c)
            }
            _ => Some(Card::new(
                key,
                &t.key,
                CardKind::Message,
                format!("Loading {what}…"),
            )),
        }
    }

    fn body(&self, t: &AttentionType) -> Vec<Card> {
        match body_of(t) {
            "late_bills" | "unmatched_entries" => {
                let entry = body_of(t) == "unmatched_entries";
                let what = if entry {
                    "unmatched entries"
                } else {
                    "late bills"
                };
                if let Some(m) = self.message(t, &self.bills, what) {
                    return vec![m];
                }
                let want = if entry {
                    "unmatched_entry"
                } else {
                    "late_bill"
                };
                self.bills
                    .ready()
                    .into_iter()
                    .flatten()
                    .filter(|b| b.attention.as_deref() == Some(want))
                    .filter(|b| {
                        self.account.is_empty() || b.account_id.as_deref() == Some(&self.account)
                    })
                    .map(|b| self.bill_card(t, b, entry))
                    .collect()
            }
            "auto_confirmed" => {
                if let Some(m) = self
                    .message(t, &self.confirmed, "what was confirmed automatically")
                    .or_else(|| self.message(t, &self.attached, "what was confirmed automatically"))
                {
                    return vec![m];
                }
                self.done_cards(t)
            }
            "uncategorized" | "reconciliation_adjustments" => {
                if let Some(m) = self.message(t, &self.review, "the accounts") {
                    return vec![m];
                }
                let key = body_of(t);
                self.review
                    .ready()
                    .map(|r| &r.accounts)
                    .into_iter()
                    .flatten()
                    .filter(|a| self.account.is_empty() || a.account_id == self.account)
                    .filter_map(|a| {
                        let n = if key == "uncategorized" {
                            a.uncategorized
                        } else {
                            a.reconciliation_adjustments
                        };
                        (n > 0).then(|| {
                            let mut c = Card::new(
                                format!("r:{key}:{}", a.account_id),
                                &t.key,
                                CardKind::Item,
                                &a.name,
                            );
                            c.lines.push(muted(words::review_count(key, n)));
                            // The account's rows that need review (the web's
                            // `/accounts/<id>?needs_review=true`): Transactions, filtered.
                            let rows = review_route(&a.account_id, &a.name);
                            c.actions.push(
                                act(ActId::Go(rows.clone()), "Open in register", Style::Link)
                                    .named(format!("Open in register: {}", a.name)),
                            );
                            c.anchor = AnchorOf::Account {
                                id: a.account_id.clone(),
                            };
                            c.open = Some(rows);
                            c.compact = true;
                            c
                        })
                    })
                    .collect()
            }
            "uncategorized_other" => {
                if let Some(m) = self.message(t, &self.review, "the transactions") {
                    return vec![m];
                }
                let other = &self.review.ready().expect("ready").uncategorized_other;
                if other.count == 0 && self.account.is_empty() && self.other_done.is_none() {
                    return Vec::new();
                }
                let mut c = Card::new("o:other".into(), &t.key, CardKind::Item, &t.title);
                c.compact = true;
                if self.account.is_empty() {
                    // The count and span are the row's own words (the heading names the type).
                    c.title = format!(
                        "{} {}, {} to {}",
                        other.count,
                        if other.count == 1 {
                            "transaction"
                        } else {
                            "transactions"
                        },
                        other
                            .oldest_date
                            .as_deref()
                            .map(words::date)
                            .unwrap_or_default(),
                        other
                            .newest_date
                            .as_deref()
                            .map(words::date)
                            .unwrap_or_default(),
                    );
                }
                // Show them: the rows on Transactions, searched as the summary says (narrowed to
                // the chosen account).
                let mut query = url::form_urlencoded::Serializer::new(String::new());
                query.append_pair("q", &other.q);
                if !self.account.is_empty() {
                    query.append_pair("account", &self.account);
                }
                let rows = Route::Transactions {
                    query: query.finish(),
                };
                c.open = Some(rows.clone());
                let busy = self.busy.contains(&c.key);
                c.actions.push(
                    act(ActId::Go(rows), "Show them", Style::Link)
                        .named(format!("Show them: {}", t.title)),
                );
                match &self.other_done {
                    Some(d) => {
                        c.status = Some(match &d.until {
                            Some(u) => format!("Snoozed until {}.", words::date(u)),
                            None => "Hidden. It won't show here again.".into(),
                        });
                        c.actions
                            .push(act(ActId::OtherRestore, "Undo", Style::Outline).enabled(!busy));
                    }
                    None => {
                        c.actions.push(
                            act(ActId::OtherSnooze, "Snooze 30d", Style::Outline).enabled(!busy),
                        );
                        c.actions.push(
                            act(ActId::OtherNever, "Don't show this again", Style::Outline)
                                .enabled(!busy),
                        );
                    }
                }
                c.error = self.errors.get(&c.key).cloned();
                vec![c]
            }
            "bank_connections" => {
                if let Some(m) = self.message(t, &self.logins, "the bank connections") {
                    return vec![m];
                }
                self.login_cards(t)
            }
            "rules_to_closed_accounts" => {
                if let Some(m) = self.message(t, &self.rules, "the rules") {
                    return vec![m];
                }
                self.rules
                    .ready()
                    .into_iter()
                    .flatten()
                    .filter(|r| r.state == "active" && r.target_closed)
                    .map(|r| {
                        let mut c = Card::new(
                            format!("c:{}", r.id),
                            &t.key,
                            CardKind::Item,
                            words::closed_target_message(&r.predicate, &r.action),
                        );
                        c.lines
                            .push(muted("Change the rule or reopen the account."));
                        c.open = Some(Route::Settings {
                            section: "rules".into(),
                        });
                        c.actions
                            .push(act(ActId::OpenRegister, "Rules", Style::Outline));
                        c
                    })
                    .collect()
            }
            "stale_prices" => self.price_cards(t),
            "split_entries" => {
                if let Some(m) = self.message(t, &self.merges, "the split entries") {
                    return vec![m];
                }
                self.merge_cards(t)
            }
            "suggestions" => self.suggestion_cards(t),
            _ => Vec::new(),
        }
    }

    fn bill_card(&self, t: &AttentionType, b: &Bill, entry: bool) -> Card {
        let key = format!("{}:{}", if entry { "e" } else { "b" }, b.transaction_id);
        let name = words::bill_name(b, entry);
        let mut c = Card::new(key.clone(), &t.key, CardKind::Item, &name);
        c.compact = true;
        c.lines.push(muted(format!(
            "{} · {}",
            b.account_name.clone().unwrap_or_default(),
            words::bill_facts(b, entry)
        )));
        if b.amount_estimated == Some(true) || b.date_estimated == Some(true) {
            c.badges.push(("Estimate".into(), Tone::Warning));
        }
        if b.schedule_status.as_deref() == Some("paused") {
            c.badges
                .push(("Scheduled transaction paused".into(), Tone::Muted));
        }
        let flow = words::flow_of(b);
        let busy = self.busy.contains(&key);
        let open_panel = match &self.panel {
            Some(Panel::Bill { id, which, .. }) if id == &b.transaction_id => Some(*which),
            _ => None,
        };
        // Only a late bill can be paid without a bank row: an unmatched entry waits for one.
        let first = if !entry && b.connected == Some(false) {
            (ActId::BillSettle, words::settle_label(flow))
        } else {
            (ActId::BillFind, words::find_label(flow, entry))
        };
        let _ = open_panel;
        c.actions
            .push(act(first.0, first.1, Style::Outline).named(format!("{}: {name}", first.1)));
        // The name, Enter and Edit entry open the row itself in its account's register.
        if let Some(id) = &b.account_id {
            c.open = Some(Route::Account {
                id: id.clone(),
                name: b.account_name.clone().unwrap_or_default(),
            });
            c.open_row = Some(b.transaction_id.clone());
        }
        if entry {
            if b.account_id.is_some() {
                c.actions.push(
                    act(ActId::EditEntry, "Edit entry", Style::Outline)
                        .named(format!("Edit entry: {name}")),
                );
            }
        } else {
            c.actions.push(
                act(ActId::BillDate, words::CHANGE_DATE, Style::Outline)
                    .named(format!("{}: {name}", words::CHANGE_DATE)),
            );
            // The web's More menu, as buttons of their own (every action has a key).
            let skip = if words::is_recurring(b) {
                words::SKIP
            } else {
                words::CANCEL
            };
            // The web's More menu as buttons of the same kind, each with its number (L33).
            c.actions
                .push(act(ActId::BillSkip, skip, Style::Outline).named(format!("{skip}: {name}")));
            if words::is_recurring(b) {
                c.actions.push(
                    act(ActId::EditSchedule, "Edit schedule", Style::Outline)
                        .named(format!("Edit schedule: {name}")),
                );
            }
            c.actions.push(
                act(ActId::BillRemind, words::REMIND, Style::Outline)
                    .named(format!("{}: {name}", words::REMIND))
                    .enabled(!busy),
            );
            if c.open.is_none() {
                c.open = Some(Route::BillsAndIncome);
            }
        }
        c.anchor = AnchorOf::Transaction {
            id: b.transaction_id.clone(),
            account_id: b.account_id.clone(),
        };
        c.error = self.errors.get(&key).cloned();
        if let Some(Panel::Bill { id, .. }) = &self.panel
            && id == &b.transaction_id
        {
            c.panel = Some(self.bill_panel_view(b, entry));
        }
        c
    }

    fn done_cards(&self, t: &AttentionType) -> Vec<Card> {
        let mut rows: Vec<(String, Card)> = Vec::new();
        for r in self.confirmed.ready().into_iter().flatten() {
            let key = format!("d:{}", r.match_id);
            let mut c = Card::new(key.clone(), &t.key, CardKind::Item, &r.label);
            c.compact = true;
            let (diff, _) = words::match_difference(
                &r.expected_amount,
                &r.posted_amount,
                &r.expected_date,
                &r.posted_date,
            );
            c.lines.push(muted(format!(
                "{} · {} on {} · {diff}",
                r.account_name,
                money(Some(&r.posted_amount)),
                words::date(&r.posted_date)
            )));
            c.actions.push(
                act(ActId::SendToReview, "Send to review", Style::Ghost)
                    .enabled(!self.busy.contains(&key)),
            );
            c.error = self.errors.get(&key).cloned();
            rows.push((r.decided_at.clone(), c));
        }
        for r in self.attached.ready().into_iter().flatten() {
            let key = format!("d:{}", r.suggestion_id);
            let mut c = Card::new(key.clone(), &t.key, CardKind::Item, &r.label);
            c.compact = true;
            c.lines.push(muted(format!(
                "{} · {} on {} · matched to the split of {}",
                r.account_name,
                money(Some(&r.posted_amount)),
                words::date(&r.posted_date),
                words::date(&r.split_date)
            )));
            c.actions.push(
                act(ActId::UndoAttached, "Undo", Style::Ghost)
                    .hint("The bank transaction comes back as it was and is never matched to this split entry again automatically")
                    .enabled(!self.busy.contains(&key)),
            );
            c.error = self.errors.get(&key).cloned();
            rows.push((r.decided_at.clone(), c));
        }
        // Newest first.
        rows.sort_by(|a, b| b.0.cmp(&a.0));
        rows.into_iter().map(|(_, c)| c).collect()
    }

    fn login_cards(&self, t: &AttentionType) -> Vec<Card> {
        let mut out = Vec::new();
        for (i, conn) in self.logins.ready().into_iter().flatten().enumerate() {
            let cid = conn.connection_id.clone().unwrap_or_else(|| i.to_string());
            if let Some(msg) = &conn.access_refused {
                let mut c = Card::new(
                    format!("l:{cid}-access"),
                    &t.key,
                    CardKind::Item,
                    "SimpleFIN Bridge",
                );
                c.lines.push(muted(msg));
                c.lines.push(line("Sign in again at SimpleFIN Bridge"));
                c.open = Some(Route::Settings {
                    section: "connections".into(),
                });
                c.actions.push(act(
                    ActId::OpenRegister,
                    "Repair in Connections",
                    Style::Outline,
                ));
                out.push(c);
            }
            for (j, login) in conn.logins.iter().enumerate() {
                let Some(action) = &login.action else {
                    continue;
                };
                let lid = login.conn_id.clone().unwrap_or_else(|| j.to_string());
                let mut c = Card::new(
                    format!("l:{cid}-{lid}"),
                    &t.key,
                    CardKind::Item,
                    login
                        .institution
                        .clone()
                        .unwrap_or_else(|| "Unknown bank".into()),
                );
                if let Some(m) = login.issue.as_ref().and_then(|i| i.message.clone()) {
                    c.lines.push(muted(m));
                }
                c.lines.push(line(match action.as_str() {
                    "repair" => "Repair it in Purser's Connections settings",
                    "simplefin_bridge" => "Sign in again at SimpleFIN Bridge",
                    _ => "Plaid no longer has this link: link it again in Connections",
                }));
                c.open = Some(Route::Settings {
                    section: "connections".into(),
                });
                c.actions.push(act(
                    ActId::OpenRegister,
                    "Repair in Connections",
                    Style::Outline,
                ));
                out.push(c);
            }
        }
        out
    }

    fn merge_cards(&self, t: &AttentionType) -> Vec<Card> {
        let mut out = Vec::new();
        for g in self.merges.ready().into_iter().flatten() {
            if !self.account.is_empty() && g.account_id != self.account {
                continue;
            }
            if g.combinations.is_empty() && g.undone.is_empty() {
                continue;
            }
            if !g.undone.is_empty() {
                let mut c = Card::new(
                    format!("mu:{}", g.account_id),
                    &t.key,
                    CardKind::Item,
                    &g.account_name,
                );
                c.lines.push(muted(format!(
                    "The bank changed a pending transaction, which undid {} this week: the split entries \
                     wait again. When the posted transaction arrives, match them in the account's register.",
                    plural(g.undone.len() as i64, "match", "matches")
                )));
                c.actions.push(
                    act(ActId::OpenRegister, "Open in register", Style::Outline)
                        .named(format!("Open in register: {}", g.account_name)),
                );
                c.open = Some(Route::Account {
                    id: g.account_id.clone(),
                    name: g.account_name.clone(),
                });
                c.anchor = AnchorOf::Account {
                    id: g.account_id.clone(),
                };
                out.push(c);
            }
            for (ix, cmb) in g.combinations.iter().enumerate() {
                let key = format!("m:{}:{ix}", g.account_id);
                let row_name = format!(
                    "{} {}",
                    words::date(&cmb.row.date),
                    money(Some(&cmb.row.amount))
                );
                let mut c = Card::new(
                    key.clone(),
                    &t.key,
                    CardKind::Item,
                    format!("{}: bank transaction {row_name}", g.account_name),
                );
                let mut table = Table {
                    headers: vec!["".into(), "Date".into(), "What".into(), "Amount".into()],
                    rows: Vec::new(),
                };
                table.rows.push(vec![
                    "Bank transaction".into(),
                    words::date(&cmb.row.date),
                    format!(
                        "{} ({})",
                        cmb.row.description.clone().unwrap_or_default(),
                        cmb.row.status
                    ),
                    money(Some(&cmb.row.amount)),
                ]);
                for e in &cmb.entries {
                    table.rows.push(vec![
                        "Split entry".into(),
                        e.date.as_deref().map(words::date).unwrap_or_default(),
                        format!(
                            "{} ({})",
                            entry_name(e),
                            words::days_from_row(e.days_from_row)
                        ),
                        money(Some(&e.amount)),
                    ]);
                }
                c.table = Some(table);
                c.lines.push(line(format!(
                    "Entries total {} · Difference from the bank transaction {}",
                    money(Some(&cmb.total)),
                    money(Some(&cmb.difference))
                )));
                if cmb.same_payee {
                    c.badges.push(("same payee".into(), Tone::Muted));
                }
                c.actions.push(
                    act(ActId::MergeReview, "Review", Style::Primary)
                        .named(format!("Review: {}, {row_name}", g.account_name)),
                );
                c.anchor = AnchorOf::Account {
                    id: g.account_id.clone(),
                };
                c.error = self.errors.get(&key).cloned();
                if let Some(Panel::Merge {
                    account,
                    combination,
                    ..
                }) = &self.panel
                    && account == &g.account_id
                    && *combination == ix
                {
                    c.panel = Some(self.merge_panel_view(g));
                }
                out.push(c);
            }
        }
        out
    }

    /// The match cards a bulk confirm takes on a type (more than one, nothing argues against).
    pub fn bulk_ids(&self, t: &AttentionType) -> Option<Vec<String>> {
        if !t.kinds.iter().any(|k| k.kind == "match") {
            return None;
        }
        let cards = self.kinds.get("match")?.0.ready()?;
        Some(
            cards
                .iter()
                .filter(|s| !self.outcomes.contains_key(&s.id))
                .filter(|s| {
                    let (_, large) = words::match_difference(
                        s.draft_str("expected_amount").unwrap_or("0"),
                        s.draft_str("posted_amount").unwrap_or("0"),
                        s.draft_str("expected_date").unwrap_or_default(),
                        s.draft_str("posted_date").unwrap_or_default(),
                    );
                    words::confirmable_in_bulk(s.draft_str("reason"), large)
                })
                .map(|s| s.id.clone())
                .collect(),
        )
    }

    fn suggestion_cards(&self, t: &AttentionType) -> Vec<Card> {
        let mut out = Vec::new();
        for k in self.kinds_of(t) {
            let (load, limit) = self
                .kinds
                .get(&k.kind)
                .cloned()
                .unwrap_or((Load::Loading, PAGE));
            let fetched: Vec<Suggestion> = match &load {
                Load::Ready(v) => v.clone(),
                Load::Failed(e) => {
                    let mut c = Card::new(
                        format!("x:{}:{}", t.key, k.kind),
                        &t.key,
                        CardKind::Message,
                        format!("Could not load the suggestions: {e}"),
                    );
                    c.actions
                        .push(act(ActId::Retry, "Retry suggestions", Style::Outline));
                    out.push(c);
                    continue;
                }
                _ => {
                    out.push(Card::new(
                        format!("x:{}:{}", t.key, k.kind),
                        &t.key,
                        CardKind::Message,
                        "Loading suggestions…",
                    ));
                    continue;
                }
            };
            let ids: HashSet<&str> = fetched.iter().map(|s| s.id.as_str()).collect();
            let kept: Vec<Suggestion> = self
                .kept_cards
                .get(&k.kind)
                .into_iter()
                .flatten()
                .filter(|s| !ids.contains(s.id.as_str()))
                .cloned()
                .collect();
            if k.kind == "match" {
                out.extend(
                    self.competing_cards(t, kept.into_iter().chain(fetched.iter().cloned())),
                );
            } else {
                out.extend(
                    kept.iter()
                        .chain(fetched.iter())
                        .map(|s| self.suggestion_card(t, s)),
                );
            }
            let total = k.count;
            let loaded = fetched.len() as u32;
            if loaded == limit && loaded < total {
                let rest = total - loaded;
                let mut c = Card::new(
                    format!("more:{}", k.kind),
                    &t.key,
                    CardKind::Message,
                    format!("{rest} more of this kind"),
                );
                c.actions.push(act(
                    ActId::More,
                    format!("Show {} more of {rest}", PAGE.min(rest)),
                    Style::Outline,
                ));
                out.push(c);
            }
        }
        out
    }

    fn match_account(&self, suggestion: &Suggestion) -> String {
        if let Some(name) = suggestion
            .draft_str("account_name")
            .filter(|name| !name.is_empty())
        {
            return name.into();
        }
        let account = suggestion.draft_str("account").unwrap_or_default();
        let id = suggestion.draft_str("account_id").unwrap_or(account);
        match self
            .accounts
            .ready()
            .and_then(|accounts| accounts.iter().find(|a| a.id == id))
        {
            Some(a) => a.name.clone(),
            None => self.account_name(account),
        }
    }

    /// What Confirm match makes of the bank row, as the register's Recommended match shows it
    /// (purser#1573): the lines it is recorded with, or its one category in a line. The card's
    /// table already has the two amounts. From the proposal's read; nothing until it has
    /// answered. A server that does not send what is recorded gets the sentence of purser#1486:
    /// "Confirm match: pays the scheduled PowerCo, category Utilities."
    fn preview_match(&self, s: &Suggestion, c: &mut Card) {
        let ids = (s.draft_str("expected_id"), s.draft_str("posted_id"));
        let Some(p) = self.proposed.ready().and_then(|all| {
            all.iter()
                .find(|p| ids == (Some(&p.expected_id), Some(&p.posted_id)))
        }) else {
            return;
        };
        let amount = s.draft_str("posted_amount").unwrap_or("0");
        let names = self.names();
        if let Some(r) = Recorded::of(p, amount, &|path| names.name(path), "USD") {
            if r.lines.is_some() {
                c.recorded = Some(r);
            } else if let Some(category) = &p.recorded_category {
                c.lines
                    .push(line(format!("Recorded as {}", self.target_name(category))));
            }
            return;
        }
        let label = s.draft_str("label").unwrap_or(&s.headline);
        let mut parts = vec![match &p.schedule_name {
            Some(name) => format!("pays the scheduled {name}"),
            None => format!("matches {label}"),
        }];
        if let Some(category) = p.expected_category.as_deref().filter(|c| !c.is_empty()) {
            parts.push(format!("category {}", self.target_name(category)));
        } else if !p.expected_lines.is_empty() {
            let lines: Vec<String> = p
                .expected_lines
                .iter()
                .map(|l| format!("{} {}", self.target_name(&l.target), money(Some(&l.amount))))
                .collect();
            parts.push(format!("split into {}", lines.join(", ")));
        }
        c.lines
            .push(line(format!("Confirm match: {}.", parts.join(", "))));
    }

    /// Ledger paths to names, from the accounts and categories the page read: a draft names
    /// both by path, and the cards show names (§17.4 "Values").
    fn names(&self) -> crate::kit::values::Names {
        let accounts = self.accounts.ready().into_iter().flatten();
        let categories = self.categories.ready().into_iter().flatten();
        crate::kit::values::Names::new(
            accounts
                .filter(|a| !a.path.is_empty())
                .map(|a| (a.path.clone(), a.name.clone()))
                .chain(categories.map(|c| (c.path.clone(), c.name.clone()))),
        )
    }

    /// An account a draft names by its path (or its id), as its name.
    pub fn account_name(&self, path: &str) -> String {
        if let Some(a) = self
            .accounts
            .ready()
            .into_iter()
            .flatten()
            .find(|a| a.id == path)
        {
            return a.name.clone();
        }
        self.names().name(path)
    }

    /// A line's target as words: a category with its parents ("Dining › Coffee"), or an
    /// account in brackets as "To Savings".
    pub fn target_name(&self, target: &str) -> String {
        match target.strip_prefix('[').and_then(|t| t.strip_suffix(']')) {
            Some(account) => format!("To {}", self.account_name(account)),
            None => self.names().with_parents(target),
        }
    }

    fn suggestion_card(&self, t: &AttentionType, s: &Suggestion) -> Card {
        let key = format!("s:{}", s.id);
        let busy = self.busy.contains(&key);
        let mut c = Card::new(
            key.clone(),
            &t.key,
            CardKind::Item,
            words::headline(&s.headline),
        );
        c.anchor = AnchorOf::Item;
        let rejecting = self.rejecting.contains(&s.id);
        let outcome = self.outcomes.get(&s.id);
        let snooze = || act(ActId::Decide("snooze", "exact"), "Snooze 30d", Style::Ghost);
        let header = |c: &mut Card| {
            c.badges.push((words::source_label(&s.source), Tone::Muted));
            if let Some(p) = s.confidence.as_deref().and_then(words::pattern_strength) {
                c.badges.push((p, Tone::Muted));
            }
            if s.seen_count > 1 {
                c.badges
                    .push((format!("checked {} times", s.seen_count), Tone::Muted));
            }
        };
        let reject_buttons = |c: &mut Card, never: &str, never_hint: &str| {
            c.actions.push(act(
                ActId::Decide("reject", "exact"),
                "Reject this one",
                Style::Danger,
            ));
            c.actions.push(
                act(
                    ActId::Decide("reject", "counterparty"),
                    never,
                    Style::Danger,
                )
                .hint(never_hint),
            );
            c.actions
                .push(act(ActId::RejectCancel, "Cancel", Style::Ghost));
            c.lines.push(muted(
                "Reject this one remembers this pattern. Never suggest again also suppresses \
                 future patterns for this account and payee. Neither changes bank transactions.",
            ));
        };
        match s.kind.as_str() {
            "match" => {
                let label = s.draft_str("label").unwrap_or(&s.headline).to_string();
                c.title = label.clone();
                c.lines.push(muted(self.match_account(s)));
                let expected_date = s.draft_str("expected_date").unwrap_or_default();
                let posted_date = s.draft_str("posted_date").unwrap_or_default();
                let estimated =
                    s.draft.get("amount_estimated").and_then(Value::as_bool) == Some(true);
                c.table = Some(Table {
                    headers: vec![
                        "Row".into(),
                        "Date".into(),
                        "Description".into(),
                        "Amount".into(),
                    ],
                    rows: vec![
                        vec![
                            "Scheduled".into(),
                            words::comparison_date(expected_date, posted_date),
                            s.draft_str("note").unwrap_or_default().into(),
                            format!(
                                "{}{}",
                                if estimated { "≈ " } else { "" },
                                money(s.draft_str("expected_amount"))
                            ),
                        ],
                        vec![
                            "Bank".into(),
                            words::comparison_date(posted_date, expected_date),
                            s.draft_str("posted_description").unwrap_or_default().into(),
                            money(s.draft_str("posted_amount")),
                        ],
                    ],
                });
                let (diff, large) = words::match_difference(
                    s.draft_str("expected_amount").unwrap_or("0"),
                    s.draft_str("posted_amount").unwrap_or("0"),
                    s.draft_str("expected_date").unwrap_or_default(),
                    s.draft_str("posted_date").unwrap_or_default(),
                );
                c.lines.push(if large { warn(diff) } else { muted(diff) });
                match s.draft_str("reason") {
                    Some("recommend") => c
                        .badges
                        .push(("Amount and payee match".into(), Tone::Success)),
                    Some("ambiguous") => c.badges.push(("Competing match".into(), Tone::Warning)),
                    Some("price_changed") => c.badges.push(("Price changed".into(), Tone::Warning)),
                    Some("payee") => c.badges.push(("Check bank text".into(), Tone::Warning)),
                    _ if large => c.badges.push(("Amount differs".into(), Tone::Warning)),
                    _ => {}
                }
                if let Some(r) = s.draft_str("reason").and_then(words::match_reason) {
                    c.lines.push(muted(r));
                }
                if outcome.is_none() {
                    self.preview_match(s, &mut c);
                }
                match outcome {
                    None => {
                        c.actions.push(act(
                            ActId::Decide("accept", "exact"),
                            "Confirm match",
                            Style::Primary,
                        ));
                        c.actions.push(act(
                            ActId::Decide("reject", "exact"),
                            "Not this one",
                            Style::Ghost,
                        ));
                    }
                    Some(Outcome::Confirmed {
                        offer,
                        price,
                        offer_text,
                        price_text,
                        offer_done,
                        price_done,
                    }) => {
                        c.status = Some("Confirmed.".into());
                        c.actions.push(act(ActId::Undo, "Undo", Style::Ghost));
                        if let Some(p) = price.as_ref().filter(|_| !*price_done) {
                            c.lines.push(line(format!(
                                "Change {label} from {} to {}?",
                                money(Some(&p.from_amount)),
                                money(Some(&p.to_amount))
                            )));
                            c.actions.push(act(
                                ActId::PriceUpdate,
                                "Update the schedule",
                                Style::Outline,
                            ));
                            c.actions
                                .push(act(ActId::PriceNo, "No thanks", Style::Ghost));
                        }
                        if let Some(t) = price_text {
                            c.lines.push(muted(t));
                        }
                        if let Some(o) = offer.as_ref().filter(|_| !*offer_done) {
                            c.lines
                                .push(line(format!("Confirm {label} automatically from now on?")));
                            if let Some(pct) = &o.suggested_percent {
                                c.actions.push(act(
                                    ActId::AmountWithin,
                                    format!("Within {pct}%"),
                                    Style::Outline,
                                ));
                            }
                            c.actions
                                .push(act(ActId::AmountAny, "Any amount", Style::Outline));
                            c.actions
                                .push(act(ActId::AmountNo, "No thanks", Style::Ghost));
                        }
                        if let Some(t) = offer_text {
                            c.lines.push(muted(t));
                        }
                    }
                    Some(Outcome::NotThis) => {
                        c.status = Some("Not this one.".into());
                        c.actions.push(act(ActId::Undo, "Undo", Style::Ghost));
                        if !matches!(&self.panel, Some(Panel::Pick { id, .. }) if id == &s.id) {
                            c.actions.push(act(
                                ActId::PickOpen,
                                "Pick the right one",
                                Style::Ghost,
                            ));
                        }
                    }
                    Some(Outcome::Picked) => {
                        c.status = Some("Matched to the transaction you picked.".into());
                    }
                    Some(Outcome::RuleCreated { .. }) => {}
                }
                self.offer_bank_text(&key, false, &mut c);
            }
            "transfer_pair" => {
                header(&mut c);
                let from = self.account_name(s.draft_str("from_account").unwrap_or_default());
                let to = self.account_name(s.draft_str("to_account").unwrap_or_default());
                let amount = s.draft_str("amount").unwrap_or("0");
                let negated = words::dec(amount)
                    .map(|d| words::dec_string(-d))
                    .unwrap_or_default();
                let outgoing_date = s.draft_str("outgoing_date").unwrap_or_default();
                let incoming_date = s.draft_str("incoming_date").unwrap_or_default();
                c.table = Some(Table {
                    headers: vec![
                        "".into(),
                        "Account".into(),
                        "Date".into(),
                        "Bank text".into(),
                        "Amount".into(),
                    ],
                    rows: vec![
                        vec![
                            "Leaves".into(),
                            from,
                            words::comparison_date(outgoing_date, incoming_date),
                            s.draft_str("outgoing_description")
                                .unwrap_or_default()
                                .into(),
                            money(Some(&negated)),
                        ],
                        vec![
                            "Arrives".into(),
                            to,
                            words::comparison_date(incoming_date, outgoing_date),
                            s.draft_str("incoming_description")
                                .unwrap_or_default()
                                .into(),
                            money(Some(amount)),
                        ],
                    ],
                });
                let gap = s
                    .draft
                    .get("date_gap_days")
                    .and_then(Value::as_i64)
                    .unwrap_or(0);
                let gap = if gap == 0 {
                    "same day".to_string()
                } else {
                    format!("{} apart", plural(gap, "day", "days"))
                };
                c.lines.push(muted(format!(
                    "{gap} · exactly opposite amounts, but no transfer signal links them on its own"
                )));
                c.lines.push(muted(
                    "Equal amounts and nearby dates do not prove a transfer. Check both bank \
                     descriptions; purchases, refunds and investment allocations can coincide.",
                ));
                c.lines.push(muted(
                    "Linking combines these transactions as one transfer. You can unlink it in the account register.",
                ));
                let linking = matches!(&self.panel, Some(Panel::Link { id, .. }) if id == &s.id);
                if rejecting {
                    c.actions.push(
                        act(
                            ActId::Decide("reject", "exact"),
                            "Not a transfer",
                            Style::Danger,
                        )
                        .hint("Never link these two transactions automatically — no rule or keyword will"),
                    );
                    c.actions
                        .push(act(ActId::RejectCancel, "Cancel", Style::Ghost));
                } else if !linking {
                    c.actions
                        .push(act(ActId::LinkOpen, "Link as transfer…", Style::Primary));
                    c.actions.push(snooze());
                    c.actions
                        .push(act(ActId::RejectAsk, "Reject", Style::Ghost));
                }
            }
            "split_backing" => {
                header(&mut c);
                let line_amount = s.draft_str("line_amount").unwrap_or("0");
                let negated = words::dec(line_amount)
                    .map(|d| words::dec_string(-d))
                    .unwrap_or_default();
                let payee = s
                    .draft_str("payee")
                    .map(|p| format!(" ({p})"))
                    .unwrap_or_default();
                c.lines.push(muted(format!(
                    "The split of {} on {}{payee} has a split entry on {} of {}, waiting for its bank transaction.",
                    words::date(s.draft_str("split_date").unwrap_or_default()),
                    self.account_name(s.draft_str("split_account").unwrap_or_default()),
                    self.account_name(s.draft_str("account").unwrap_or_default()),
                    money(Some(&negated))
                )));
                let rows = s
                    .draft
                    .get("rows")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                c.table = Some(Table {
                    headers: vec![
                        format!(
                            "Bank transaction on {}",
                            self.account_name(s.draft_str("account").unwrap_or_default())
                        ),
                        "Status".into(),
                        "Amount".into(),
                    ],
                    rows: rows
                        .iter()
                        .map(|r| {
                            vec![
                                words::date(
                                    r.get("date").and_then(Value::as_str).unwrap_or_default(),
                                ),
                                crate::kit::values::humanize(
                                    r.get("status").and_then(Value::as_str).unwrap_or_default(),
                                ),
                                money(r.get("amount").and_then(Value::as_str)),
                            ]
                        })
                        .collect(),
                });
                c.lines.push(muted(if rows.len() > 1 {
                    "These bank transactions arrived together and add up to the entry exactly. Match them and the money counts once."
                } else {
                    "Its amount is exactly the entry's. Match it and the money counts once instead of twice."
                }));
                let linking = matches!(&self.panel, Some(Panel::Link { id, .. }) if id == &s.id);
                if !linking {
                    c.actions.push(
                        act(ActId::LinkOpen, "Match to the split entry…", Style::Primary)
                            .hint("The bank transaction becomes the split entry's record on that account, without changing the split"),
                    );
                }
                c.actions.push(snooze());
                c.actions.push(
                    act(ActId::Decide("reject", "exact"), "Not this one", Style::Danger)
                        .hint("Remembered: this bank transaction is never matched to that split entry, by a card or on its own"),
                );
            }
            "split" => {
                header(&mut c);
                let mut facts = format!(
                    "{} on {} · {}",
                    money(s.draft_str("amount")),
                    self.account_name(s.draft_str("account").unwrap_or_default()),
                    words::date(s.draft_str("date").unwrap_or_default())
                );
                if let Some(p) = s.draft_str("payee") {
                    facts.push_str(&format!(" · {p}"));
                }
                if s.draft_str("schedule_id").is_some() {
                    let diff = s
                        .draft_str("difference")
                        .filter(|d| words::dec(d).is_some_and(|d| !d.is_zero()))
                        .map(|d| format!(", {} different", money(Some(d))))
                        .unwrap_or_default();
                    facts.push_str(&format!(
                        " · the lines of the schedule {}{diff}",
                        s.draft_str("schedule").unwrap_or_default()
                    ));
                } else if let Some(t) = s.draft_str("template_amount") {
                    facts.push_str(&format!(" · last time {}", money(Some(t))));
                }
                c.lines.push(muted(facts));
                let lines = s
                    .draft
                    .get("lines")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                c.table = Some(Table {
                    headers: vec!["Line".into(), "Amount".into(), "Backed by".into()],
                    rows: lines
                        .iter()
                        .map(|l| {
                            let target =
                                l.get("target").and_then(Value::as_str).unwrap_or_default();
                            let account = target.starts_with('[') && target.ends_with(']');
                            let name = self.target_name(target);
                            let memo = l
                                .get("memo")
                                .and_then(Value::as_str)
                                .map(|m| format!(" · {m}"))
                                .unwrap_or_default();
                            let backing = l
                                .get("backing_ids")
                                .and_then(Value::as_array)
                                .map(Vec::len)
                                .unwrap_or(0);
                            vec![
                                format!("{name}{memo}"),
                                money(l.get("amount").and_then(Value::as_str)),
                                if !account {
                                    String::new()
                                } else if backing > 0 {
                                    plural(backing as i64, "bank transaction", "bank transactions")
                                } else {
                                    "none yet".into()
                                },
                            ]
                        })
                        .collect(),
                });
                if rejecting {
                    reject_buttons(
                        &mut c,
                        "Never for this payee",
                        "Never suggest splitting this payee's rows on this account again",
                    );
                } else {
                    c.actions.push(act(
                        ActId::Decide("accept", "exact"),
                        "Split like this",
                        Style::Primary,
                    ));
                    c.actions.push(snooze());
                    c.actions
                        .push(act(ActId::RejectAsk, "Reject", Style::Ghost));
                }
            }
            "trade_rule" => {
                header(&mut c);
                if let Some(Outcome::RuleCreated { projected, .. }) = outcome {
                    c.status = Some(format!(
                        "Rule created as a draft. It matches {projected} row(s) in your history today. \
                         Active, it marks new rows like these as a securities trade as they arrive."
                    ));
                    c.actions
                        .push(act(ActId::Activate, "Activate", Style::Primary));
                    c.actions
                        .push(act(ActId::LeaveDraft, "Leave as draft", Style::Ghost));
                } else {
                    let field = match s.draft_str("match_field").unwrap_or_default() {
                        "payee" => "payee",
                        "description" => "description",
                        _ => "payee or description",
                    };
                    let mode = match s.draft_str("match_mode").unwrap_or_default() {
                        "equals" => "is",
                        "prefix" => "starts with",
                        _ => "contains",
                    };
                    let direction = match s.draft_str("direction") {
                        Some("debit") => "money out (buys)",
                        Some("credit") => "money in (sells)",
                        _ => "either direction",
                    };
                    c.lines.push(line(format!(
                        "On {}: {field} {mode} \"{}\" · {direction} → Securities trade",
                        self.account_name(s.draft_str("account").unwrap_or_default()),
                        s.draft_str("match_text").unwrap_or_default()
                    )));
                    if let Some(n) = s
                        .evidence_summary
                        .get("projected_matches")
                        .and_then(Value::as_u64)
                    {
                        c.lines.push(line(words::rule_count_line(n, "mark", "row")));
                    }
                    self.evidence_line(&mut c, s, "marked row(s)");
                    if rejecting {
                        reject_buttons(
                            &mut c,
                            "Never for this account",
                            "Never suggest a securities-trade rule for this account again",
                        );
                    } else {
                        c.actions.push(
                            act(
                                ActId::Decide("accept", "exact"),
                                "Create draft rule",
                                Style::Primary,
                            )
                            .hint("Creates the rule as a draft; activating it is the next step"),
                        );
                        c.actions.push(snooze());
                        c.actions
                            .push(act(ActId::RejectAsk, "Reject", Style::Ghost));
                    }
                }
            }
            "sign_change" => {
                let count = s.draft.get("count").and_then(Value::as_i64).unwrap_or(0);
                c.title = format!(
                    "The bank re-sent {} with the opposite sign",
                    plural(count, "transaction", "transactions")
                );
                c.lines.push(muted(self.match_account(s)));
                let skipped = s.draft.get("skipped").and_then(Value::as_i64).unwrap_or(0);
                let imported = s.draft.get("imported").and_then(Value::as_i64).unwrap_or(0);
                let mut text = format!(
                    "Purser already had {}. The bank may have changed how it signs amounts on \
                     this account, so new transactions there may be landing backwards.",
                    if count == 1 { "it" } else { "them" }
                );
                if skipped > 0 {
                    text.push_str(&format!(" {} skipped.", plural(skipped, "copy", "copies")));
                }
                if imported > 0 {
                    text.push_str(&format!(
                        " {} of a pending transaction imported, as usual.",
                        plural(imported, "copy", "copies")
                    ));
                }
                c.lines.push(line(text));
                let pairs = s
                    .draft
                    .get("pairs")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                c.table = Some(Table {
                    headers: vec![
                        "Date".into(),
                        "Bank sent before".into(),
                        "Bank sends now".into(),
                    ],
                    rows: pairs
                        .iter()
                        .map(|p| {
                            let voided = p.get("voided").and_then(Value::as_bool) == Some(true);
                            vec![
                                words::date(
                                    p.get("date").and_then(Value::as_str).unwrap_or_default(),
                                ),
                                money(p.get("was").and_then(Value::as_str)),
                                format!(
                                    "{}{}",
                                    money(p.get("now").and_then(Value::as_str)),
                                    if voided {
                                        " (you voided this one; skipped)"
                                    } else {
                                        ""
                                    }
                                ),
                            ]
                        })
                        .collect(),
                });
                if count > pairs.len() as i64 {
                    c.lines
                        .push(muted(format!("and {} more", count - pairs.len() as i64)));
                }
                let invert = s.draft.get("feed_invert").and_then(Value::as_bool) == Some(true);
                c.lines.push(line(format!(
                    "What to do: check this account's new transactions. If the bank now sends every \
                     kind of transaction with the opposite sign, {} “The bank sends amounts with the \
                     opposite sign” in the account's feed settings, then correct any new transaction \
                     that landed backwards.",
                    if invert { "turn off" } else { "turn on" }
                )));
                c.actions.push(act(
                    ActId::Decide("accept", "exact"),
                    "Acknowledge",
                    Style::Primary,
                ));
                if let Some(id) = s.draft_str("account_id") {
                    c.actions.push(act(
                        ActId::FeedSettings(id.into(), self.match_account(s)),
                        "Feed settings",
                        Style::Outline,
                    ));
                }
            }
            _ => {
                // schedule (and a kind this page draws as one).
                header(&mut c);
                self.evidence_line(&mut c, s, "occurrences");
                let first = s.draft_str("dtstart").unwrap_or_default();
                let estimated = s.draft_str("amount_type") == Some("estimated");
                let amount = s.draft_str("amount");
                let earlier = earlier_charges(s);
                c.lines.push(muted(format!(
                    "Creates an active scheduled transaction on {}; no payment is sent. First \
                     date: {}. Amount: {}{}{earlier}. Pause or edit it from Bills & income.",
                    self.account_name(s.draft_str("account").unwrap_or_default()),
                    words::date(first),
                    if estimated { "about " } else { "" },
                    money(amount)
                )));
                if rejecting {
                    reject_buttons(
                        &mut c,
                        "Never for this payee",
                        "Never suggest this payee/counterparty on this account again",
                    );
                } else {
                    c.actions.push(act(
                        ActId::Decide("accept", "exact"),
                        "Create scheduled transaction",
                        Style::Primary,
                    ));
                    c.actions.push(snooze());
                    c.actions
                        .push(act(ActId::RejectAsk, "Reject", Style::Ghost));
                }
            }
        }
        if !rejecting && outcome.is_none() {
            let edit = match s.kind.as_str() {
                "schedule" => Some("Edit first"),
                "trade_rule" => Some("Edit & accept"),
                "split" => Some("Edit…"),
                _ => None,
            };
            if let Some(label) = edit {
                c.actions
                    .push(act(ActId::EditSuggestion, label, Style::Outline));
            }
        }
        let ids = selection_ids(s);
        if !ids.is_empty() {
            c.actions
                .push(act(ActId::Selection(ids), selection_label(s), Style::Link));
        }
        // The web's order, which the number keys follow: the card's decision, Edit, the rest,
        // then Evidence and the links.
        c.actions.sort_by_key(|a| match (&a.id, a.style) {
            (_, Style::Primary) => 0,
            (ActId::EditSuggestion, _) => 1,
            (ActId::Evidence, _) | (_, Style::Link) => 3,
            _ => 2,
        });
        for a in &mut c.actions {
            if busy {
                a.enabled = false;
            }
        }
        c.error = self.errors.get(&key).cloned();
        c.panel = match &self.panel {
            Some(
                p @ (Panel::Link { id, .. } | Panel::Pick { id, .. } | Panel::Evidence { id, .. }),
            ) if id == &s.id => Some(self.suggestion_panel_view(p, s)),
            _ => None,
        };
        c
    }

    /// "3 occurrences from A to B · 15.99 · monthly", the warnings, the agent's note, and the
    /// evidence button.
    fn evidence_line(&self, c: &mut Card, s: &Suggestion, noun: &str) {
        let e = &s.evidence_summary;
        let count = e.get("count").and_then(Value::as_u64).unwrap_or(0);
        let mut text = if count > 0 {
            format!("{count} {noun}")
        } else {
            "no history".into()
        };
        if let (Some(f), Some(l)) = (
            e.get("first").and_then(Value::as_str),
            e.get("last").and_then(Value::as_str),
        ) {
            if f == l {
                text.push_str(&format!(" on {}", words::date(f)));
            } else {
                text.push_str(&format!(" from {} to {}", words::date(f), words::date(l)));
            }
        }
        if let Some(r) = e.get("amount_range") {
            let low = r.get("low").and_then(Value::as_str);
            let high = r.get("high").and_then(Value::as_str);
            if low == high {
                text.push_str(&format!(" · {}", money(low)));
            } else {
                text.push_str(&format!(" · {} to {}", money(low), money(high)));
            }
        }
        if let Some(cad) = e.get("cadence").and_then(Value::as_str) {
            text.push_str(&format!(" · {cad}"));
        }
        c.lines.push(muted(text));
        if let Some(w) = e.get("warning").and_then(Value::as_str) {
            c.lines.push(warn(w));
        }
        if e.get("price_changed").and_then(Value::as_bool) == Some(true) {
            c.lines.push(warn(format!(
                "Recent amount changed to {}. Verify the current price before creating a schedule.",
                money(e.get("latest_amount").and_then(Value::as_str))
            )));
        }
        if let Some(n) = e.get("note").and_then(Value::as_str) {
            c.lines.push(line(format!("Agent's note: {n}")));
        }
        let open = matches!(&self.panel, Some(Panel::Evidence { id, .. }) if id == &s.id);
        c.actions.push(act(
            ActId::Evidence,
            if open { "Hide evidence" } else { "Evidence" },
            Style::Ghost,
        ));
    }
}

fn entry_name(e: &CombinationEntry) -> String {
    e.payee
        .clone()
        .or_else(|| e.memo.clone())
        .unwrap_or_else(|| "Split".into())
}

/// ", was $120.00" (or ", earlier $118.00 to $120.00") after a fixed draft's amount.
fn earlier_charges(s: &Suggestion) -> String {
    let Some(r) = s.evidence_summary.get("earlier_amount_range") else {
        return String::new();
    };
    if s.draft_str("amount_type") == Some("estimated") {
        return String::new();
    }
    let (Some(low), Some(high), Some(latest)) = (
        r.get("low").and_then(Value::as_str),
        r.get("high").and_then(Value::as_str),
        s.draft_str("amount"),
    ) else {
        return String::new();
    };
    if low == high {
        if words::dec(low) == words::dec(latest) {
            String::new()
        } else {
            format!(", was {}", money(Some(low)))
        }
    } else {
        format!(", earlier {} to {}", money(Some(low)), money(Some(high)))
    }
}

/// Where an account's "Open in register" goes: its register with Needs review on (the web's
/// `/accounts/<id>?needs_review=true`).
fn review_route(account_id: &str, name: &str) -> Route {
    Route::AccountReview {
        id: account_id.to_string(),
        name: name.to_string(),
    }
}

/// The link to the rows a suggestion is about, in the web's words for its kind.
fn selection_label(s: &Suggestion) -> String {
    match s.kind.as_str() {
        "match" => "Details".into(),
        "transfer_pair" => "Inspect both transactions".into(),
        "split" => "Inspect the transaction".into(),
        "split_backing" => {
            let several = s.draft["rows"].as_array().is_some_and(|r| r.len() > 1);
            format!(
                "Inspect the split and {}",
                if several {
                    "the bank transactions"
                } else {
                    "the bank transaction"
                }
            )
        }
        _ => "Inspect transactions".into(),
    }
}

fn selection_ids(s: &Suggestion) -> Vec<String> {
    let fields: &[&str] = match s.kind.as_str() {
        "match" => &["expected_id", "posted_id"],
        "transfer_pair" => &["outgoing_id", "incoming_id"],
        "split" => &["transaction_id"],
        "split_backing" => &["split_transaction_id"],
        _ => return vec![],
    };
    let mut ids: Vec<_> = fields
        .iter()
        .filter_map(|k| s.draft_str(k))
        .map(String::from)
        .collect();
    if s.kind == "split_backing" {
        ids.extend(
            s.draft["rows"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|row| row["id"].as_str())
                .map(String::from),
        );
    }
    ids
}
#[cfg(test)]
mod selection_tests {
    use super::*;
    #[test]
    fn split_backing_opens_the_split_then_its_bank_rows() {
        let s = Suggestion {
            kind: "split_backing".into(),
            draft: json!({"split_transaction_id":"s","rows":[{"id":"a"},{"id":"b"}]}),
            ..Default::default()
        };
        assert_eq!(selection_ids(&s), ["s", "a", "b"]);
    }
}
