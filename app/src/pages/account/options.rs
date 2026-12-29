//! The forms behind an account's options (DESIGN.md §5, §17.3, §17.4 "Forms"; issue #81, L90):
//! the account page's Account options menu, its loan and property cards, and the Accounts
//! page's Add account and Add asset. Each form opens in the side sheet over the page's right
//! side, with labelled fields, the date field and real choices, in the web's words
//! (`components/register/AccountHeader.tsx`, `AssetPanel.tsx`, `loans/LoanTermsForm.tsx`,
//! `AddAssetForm.tsx`). Every amount stays a decimal string; every result is a sentence.
//!
//! A preview keeps the exact body it checked (Reconcile, Merge split entries, Sell or dispose,
//! Starting balance), so editing a field always asks for a new preview.
//!
//! Reconcile has two forms: a bank account chooses which not-cleared transactions the bank's
//! figure includes ([`reconcile`], L134); the others keep the statement form here.
//!
//! The menu's items are [`menu`]; the account page's cards (`cards.rs`) open a [`Task`] through
//! [`Options::new`] and draw the entity it returns over the page.
mod merge;
mod reconcile;
use super::{Backend, send};
use crate::kit::controls::{self, Kind as ButtonKind};
use crate::kit::date_field::DateField;
use crate::kit::field::{Choice, Field, Opt, money_problem, tag};
use crate::kit::menu::Item;
use crate::kit::sheet::{Return, Sheet};
use crate::kit::values as v;
use crate::pages::bills::widgets::{note, text_input};
use crate::ui::{self, PressExt as _};
use gpui::{
    AnyElement, App, Context, Entity, EventEmitter, FocusHandle, Focusable as _, IntoElement,
    Render, Window, div, prelude::*, px,
};
use gpui_component::checkbox::Checkbox;
use gpui_component::{Disableable as _, input::InputState};
use merge::merge_body;
use serde_json::{Value, json};
use std::collections::BTreeSet;

/// One account option: a form in the sheet, or (Hide, Unhide, Reopen) one step from the menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Task {
    Add,
    Asset,
    Rename,
    Type,
    Threshold,
    Limit,
    Statement,
    Hide,
    Show,
    Close,
    Reopen,
    Reconcile,
    StartingBalance,
    Merge,
    Terms,
    Rate,
    /// Record balance (a loan) or Record value (a property): the lender's or the appraiser's
    /// figure on a date; Purser posts the difference.
    Record,
    /// Change balance or Change value: a change the register does not show.
    Change,
    AssetDetails,
    Dispose,
    /// Kind and tax type (a brokerage account).
    Investment,
    /// Where a brokerage account's holdings come from, and its switches.
    Holdings,
    Feed,
    Security,
}

/// Is this account a loan (its words say "balance" where a property's say "value")?
fn is_loan(detail: &Value) -> bool {
    detail["type"] == "loan"
}

impl Task {
    /// The sheet's title, in the web's words.
    pub fn title(self, detail: &Value) -> String {
        use Task::*;
        let loan = is_loan(detail);
        match self {
            Add => "Add account",
            Asset => "Add asset",
            Rename => "Rename",
            Type => "Account type",
            Threshold => "Minimum balance",
            Limit => "Credit limit",
            Statement => "Statement closing day",
            Hide => "Hide",
            Show => "Unhide",
            Close => "Close account",
            Reopen => "Reopen",
            Reconcile => "Reconcile",
            StartingBalance => "Starting balance from bank",
            Merge => "Match split entries",
            Terms => "Loan terms",
            Rate => "Rate change",
            Record if loan => "Record balance",
            Record => "Record value",
            Change if loan => "Change balance",
            Change => "Change value",
            AssetDetails => "Edit details",
            Dispose => "Sell or dispose",
            Investment => "Kind and tax type",
            Holdings => "Holdings",
            Feed => "Bank feed settings",
            Security => "Secured by",
        }
        .to_string()
    }

    fn preview(self) -> bool {
        matches!(
            self,
            Self::Reconcile | Self::Merge | Self::Dispose | Self::StartingBalance
        )
    }
}

/// The account types an account can be changed among (the server's `CHANGEABLE_TYPES`,
/// decision 415): they behave alike.
pub const CHANGEABLE: &[(&str, &str)] = &[
    ("checking", "Checking"),
    ("savings", "Savings"),
    ("cash", "Cash"),
];
/// The types a minimum balance applies to (the server's `FLOOR_TYPES`).
fn floor_type(t: &str) -> bool {
    matches!(t, "checking" | "savings" | "cash")
}
const NEW_TYPES: &[(&str, &str)] = &[
    ("checking", "Checking"),
    ("savings", "Savings"),
    ("cash", "Cash"),
    ("credit_card", "Credit card"),
    ("brokerage", "Brokerage"),
    ("loan", "Loan"),
];
/// The web's `ASSET_KIND_LABELS`.
pub const ASSET_KINDS: &[(&str, &str)] = &[
    ("house", "House"),
    ("land", "Land"),
    ("car", "Car"),
    ("boat", "Boat"),
    ("rv", "RV"),
    ("jewelry", "Jewelry"),
    ("art", "Art & collectibles"),
    ("equipment", "Equipment"),
    ("other", "Other"),
];
/// The web's `INVESTMENT_KIND_LABELS`.
pub const INVESTMENT_KINDS: &[(&str, &str)] = &[
    ("brokerage", "Brokerage"),
    ("stock_plan", "Stock plan"),
    ("traditional_ira", "Traditional IRA"),
    ("roth_ira", "Roth IRA"),
    ("401k", "401(k) or 403(b)"),
    ("roth_401k", "Roth 401(k)"),
    ("hsa", "HSA"),
    ("529", "529 plan"),
    ("other", "Other"),
];
const INVESTMENT_GROUPS: &[(&str, &str)] = &[
    ("brokerage", "Brokerage"),
    ("retirement", "Retirement"),
    ("other", "Other"),
];
const FEED_BASIS: &[(&str, &str)] = &[
    ("total", "the holding's total"),
    ("per_share", "per share"),
    ("ignore", "not to be used"),
];
const DRIFT_BASIS: &[(&str, &str)] = &[
    ("", "Auto"),
    ("pending_inclusive", "Pin incl. pending"),
    ("posted_only", "Pin posted only"),
];
const STATEMENT_BASIS: &[(&str, &str)] = &[
    ("posted", "Posted only"),
    ("pending_inclusive", "Posted and pending"),
];
const CHANGE_KINDS: &[(&str, &str)] = &[
    ("revaluation", "Change in value"),
    ("capital", "Money put in"),
];
/// The web's `LOAN_KINDS`.
pub const LOAN_KINDS: &[(&str, &str)] = &[
    ("mortgage", "Mortgage"),
    ("heloc", "HELOC"),
    ("home_equity", "Home equity"),
    ("auto", "Auto"),
    ("student", "Student"),
    ("personal", "Personal"),
    ("other", "Other"),
];
/// The web's `PAYMENT_PERIODS`.
pub const PAYMENT_PERIODS: &[(&str, &str)] = &[
    ("monthly", "Monthly"),
    ("semimonthly", "Twice a month"),
    ("biweekly", "Every two weeks"),
    ("weekly", "Weekly"),
];
/// The web's `INTEREST_METHODS`.
const INTEREST_METHODS: &[(&str, &str)] = &[
    ("monthly", "Monthly, on the balance"),
    ("daily_simple", "Daily simple interest"),
    ("semiannual_compound", "Compounded semi-annually"),
];
const RATE_TYPES: &[(&str, &str)] = &[("fixed", "Fixed"), ("adjustable", "Adjustable")];
const RESET: &[(&str, &str)] = &[("false", "Only if none yet"), ("true", "Recalculate")];

/// The Account options menu for this account (the web's, `AccountHeader.tsx`): what an
/// account of its type offers, then Reconcile and Merge split entries, then Hide and Close.
/// Bank feed settings only for an administrator, as the web.
pub fn menu(detail: &Value, admin: bool) -> Vec<Item<Task>> {
    use Task::*;
    if !detail["closed_at"].is_null() {
        return vec![Item::new(Reopen, "reopen", "Reopen…")];
    }
    let kind = detail["type"].as_str().unwrap_or_default();
    let mut items = vec![Item::new(Rename, "rename", "Rename…").key("F2")];
    if CHANGEABLE.iter().any(|(k, _)| *k == kind) {
        items.push(Item::new(Type, "type", "Account type…"));
    }
    if kind == "loan" {
        items.push(Item::new(Terms, "terms", "Loan terms…"));
        items.push(Item::new(Security, "secured-by", "Secured by…"));
    }
    if floor_type(kind) {
        let label = if detail["min_balance"].is_null() {
            "Set minimum balance…"
        } else {
            "Change minimum balance…"
        };
        items.push(Item::new(Threshold, "threshold", label));
    }
    if kind == "credit_card" {
        let label = if detail["credit_limit"].is_null() {
            "Set credit limit…"
        } else {
            "Change credit limit…"
        };
        items.push(Item::new(Limit, "limit", label));
        items.push(Item::new(Statement, "statement", "Statement closing day…"));
    }
    if kind == "brokerage" {
        items.push(Item::new(Investment, "investment", "Kind and tax type…"));
        if admin || detail["holdings_source"] == "feed" {
            items.push(Item::new(Holdings, "holdings", "Holdings…"));
        }
    }
    let fed = crate::register::wire::has_feed(detail);
    if fed && matches!(kind, "checking" | "savings" | "cash" | "credit_card") {
        items.push(Item::new(
            StartingBalance,
            "starting-balance",
            "Starting balance from bank…",
        ));
    }
    if fed && admin {
        items.push(Item::new(Feed, "feed", "Bank feed settings…"));
    }
    items.push(Item::new(Reconcile, "reconcile", "Reconcile…").group());
    items.push(Item::new(Merge, "merge", "Match split entries…"));
    let hidden = !detail["hidden_at"].is_null();
    items.push(
        Item::new(
            if hidden { Show } else { Hide },
            "hide",
            if hidden { "Unhide" } else { "Hide" },
        )
        .group(),
    );
    items.push(Item::new(Close, "close", "Close account…").destructive());
    items
}

// ---- Fields ------------------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Text,
    Money,
    Whole,
    Date,
    /// A drop-down of named choices.
    List(&'static [(&'static str, &'static str)]),
    /// Two to four choices side by side.
    Segments(&'static [(&'static str, &'static str)]),
    /// On or off, with its words beside the box.
    Check,
    /// An expense category (the loan's interest), searchable.
    Category,
    /// A leaf category for a closing balance, searchable.
    Leaf,
    /// One of the person's assets (property accounts).
    Property,
}

#[derive(Clone, Copy)]
struct Spec {
    key: &'static str,
    label: &'static str,
    kind: Kind,
    help: &'static str,
    placeholder: &'static str,
    /// Empty is allowed (sent as nothing, or as null when `nullable`).
    optional: bool,
    nullable: bool,
    /// Behind "Change the path…" (Rename) or "Adjustable" (Loan terms).
    hidden_unless: Option<&'static str>,
}

fn spec(key: &'static str, label: &'static str, kind: Kind) -> Spec {
    Spec {
        key,
        label,
        kind,
        help: "",
        placeholder: "",
        optional: false,
        nullable: false,
        hidden_unless: None,
    }
}
impl Spec {
    fn help(self, help: &'static str) -> Self {
        Self { help, ..self }
    }
    fn example(self, placeholder: &'static str) -> Self {
        Self {
            placeholder,
            ..self
        }
    }
    fn optional(self) -> Self {
        Self {
            optional: true,
            ..self
        }
    }
    fn nullable(self) -> Self {
        Self {
            optional: true,
            nullable: true,
            ..self
        }
    }
    fn behind(self, switch: &'static str) -> Self {
        Self {
            hidden_unless: Some(switch),
            ..self
        }
    }
}

/// The fields of a task's form, in order.
fn fields(task: Task, detail: &Value) -> Vec<Spec> {
    use Kind::*;
    use Task::*;
    let loan = is_loan(detail);
    match task {
        Add => vec![
            spec("name", "Name", Text).example("Everyday Checking"),
            spec("type", "Account type", List(NEW_TYPES)),
            spec("path", "Path", Text)
                .optional()
                .example("assets.bank.everyday_checking")
                .help("Where the account sits in the ledger. Leave empty for the type's usual place."),
            spec("currency", "Currency", Text).example("USD"),
        ],
        Asset => vec![
            spec("name", "Name", Text).example("Main house"),
            spec("asset_kind", "Kind", List(ASSET_KINDS)),
            spec("acquired_on", "Purchased on", Date).optional(),
            spec("purchase_price", "Purchase price", Money)
                .optional()
                .example("450000.00"),
            spec("asset_description", "Description", Text)
                .optional()
                .example("Address, VIN, notes")
                .help("Stored encrypted."),
            spec("path", "Path", Text)
                .optional()
                .example("assets.main_house")
                .help("Leave empty to place it under assets by its name."),
        ],
        Rename => vec![
            spec("name", "Account name", Text),
            spec("path", "Account path", Text)
                .behind("path")
                .help("Changing the path moves this account and all accounts beneath it."),
            spec("description", "Account description", Text)
                .nullable()
                .behind("path"),
        ],
        Type => vec![spec("type", "Account type", Segments(CHANGEABLE)).help(
            "Checking, savings and cash accounts work the same way in Purser: the type changes the account's icon. Nothing in the register changes.",
        )],
        Threshold => vec![
            spec("min_balance", "Minimum balance", Money)
                .example("500.00")
                .help("Purser warns when the next 30 days project a balance below this minimum."),
        ],
        Limit => vec![
            spec("credit_limit", "Credit limit", Money)
                .example("10000.00")
                .help("Purser warns when the next 30 days project an amount owed above this limit."),
        ],
        Statement => vec![spec("statement_close_day", "Statement closing day", Whole)
            .example("15")
            .help("The day of the month the statement closes (a later day than the month has means its last day). Card payments set to the statement cycle pay what the statement showed.")],
        Close => {
            if needs_adjustment(detail) {
                vec![spec("adjustment_category", "Balancing category", Leaf)]
            } else {
                vec![]
            }
        }
        Reconcile => vec![
            spec("as_of", "Statement date", Date),
            spec("statement_balance", "Statement balance", Money).example("1250.00"),
            spec("basis", "The statement includes", Segments(STATEMENT_BASIS)),
            spec("note", "Note", Text).optional(),
        ],
        StartingBalance => vec![spec(
            "reset",
            "An existing starting balance",
            Segments(RESET),
        )],
        Record => vec![
            spec("statement_balance", if loan { "Owed" } else { "Worth" }, Money)
                .example(if loan { "198950.00" } else { "612500.00" }),
            spec("as_of", "On", Date),
            spec("note", "Source", Text)
                .optional()
                .example(if loan { "Lender statement" } else { "Appraisal" }),
        ],
        Change => {
            let mut f = vec![
                spec("amount", "Change", Money).example(if loan {
                    "300.00 or -120.00"
                } else {
                    "25000.00 or -4000.00"
                }),
                spec("as_of", "On", Date),
            ];
            if !loan {
                f.push(spec("kind", "What it is", Segments(CHANGE_KINDS)));
            }
            f.push(spec("note", "Note", Text).optional());
            f
        }
        AssetDetails => vec![
            spec("asset_kind", "Kind", List(ASSET_KINDS)),
            spec("acquired_on", "Acquired", Date).nullable(),
            spec("asset_description", "Description", Text)
                .nullable()
                .example("Address, VIN, notes")
                .help("Stored encrypted."),
            spec("revalue_after_days", "Remind after (days)", Whole)
                .nullable()
                .example("35")
                .help("With a reminder, Purser flags the asset (and tells your agent) when its value has not been updated for that many days. Leave it empty for no reminder."),
        ],
        Dispose => vec![
            spec("as_of", "Sold or disposed of on", Date),
            spec("note", "Note", Text).optional().example("Sold"),
        ],
        Investment => {
            let mut f = vec![
                spec("investment_kind", "Kind", List(INVESTMENT_KINDS)),
                spec("investment_group", "Group", List(INVESTMENT_GROUPS)),
                spec("tax_treatment", "Tax type", List(v::TAX_TREATMENTS)).help(
                    "The kind sets the group and tax type; change either for an account they do not fit (one outside the US, say). The group is the account's heading under Investments.",
                ),
            ];
            // Only where Purser records the sales (decision 370).
            if detail["holdings_source"] == "manual" {
                f.push(spec("lot_method", "Lots sold first", List(v::LOT_METHODS)).help(
                    "A sale that names no lots takes these first when every share is in a lot. A sale with shares outside every lot, and a transfer out, still name their lots.",
                ));
            }
            f
        }
        Holdings => vec![], // built in `holdings_fields`: it depends on who is signed in.
        Feed => {
            let mut f = vec![
                spec("feed_invert", "The bank sends amounts with the opposite sign", Check).help(
                    "Turn on when the bank sends this account's money in as negative and money out as positive. Purser flips the sign of every transaction it imports from now on; transactions already in the register keep theirs, so correct any that landed backwards.",
                ),
                spec("feed_start", "First day of the bank feed", Date).nullable(),
            ];
            if detail["type"] == "brokerage" {
                f.push(spec("feed_cost_basis", "Cost basis from the feed is", List(FEED_BASIS)).help(
                    "A cost basis that matches shares times the purchase price is the holding's total, and one equal to the purchase price is per share. Otherwise this says what the bank's cost basis is: the holding's total, its cost per share (Purser multiplies it by the shares), or a figure not to use (the basis stays unknown and no gain is shown, even when the bank sends only a purchase price). It applies from the next sync.",
                ));
            }
            if matches!(
                detail["type"].as_str(),
                Some("checking" | "savings" | "cash" | "credit_card")
            ) || detail["feed_balance_is_cash"] == true
            {
                f.push(
                    spec("drift_basis_override", "Drift basis", List(DRIFT_BASIS))
                        .nullable()
                        .help("Measured against the ledger balance including pending transactions, or posted transactions only for a bank that leaves pending charges out of its balance."),
                );
            }
            f
        }
        Security => vec![spec("secured_by_id", "Asset", Property).nullable().help(
            "The asset this loan is secured by; its page then shows its equity.",
        )],
        Terms => vec![
            spec("kind", "Kind", List(LOAN_KINDS)),
            spec("original_amount", "Original amount", Money),
            spec("started_on", "Started", Date),
            spec("term_months", "Term (months)", Whole),
            spec("first_payment_on", "First payment", Date).optional(),
            spec("payment_frequency", "Payments", List(PAYMENT_PERIODS)),
            spec("required_payment", "Principal and interest", Money)
                .nullable()
                .help("Worked out from the terms. Type your lender's figure to use it instead."),
            spec("interest_category_id", "Interest category", Category)
                .nullable()
                .help("Pick a category used only for this loan's interest."),
            spec("interest_method", "How interest is charged", List(INTEREST_METHODS)),
            spec("rate_type", "Rate", Segments(RATE_TYPES)),
            spec("annual_rate", "Original annual rate (%)", Text),
            spec("index", "Index", Text).optional().behind("adjustable"),
            spec("margin", "Margin (%)", Text).optional().behind("adjustable"),
            spec("first_change_on", "First change", Date).behind("adjustable"),
            spec("every_months", "Then every (months)", Whole).behind("adjustable"),
            spec("first", "First cap (%)", Text).optional().behind("adjustable"),
            spec("each", "Each cap (%)", Text).optional().behind("adjustable"),
            spec("lifetime", "Lifetime cap (%)", Text).optional().behind("adjustable"),
            spec("floor", "Floor (%)", Text).optional().behind("adjustable"),
            spec("interest_only_until", "Interest only until", Date).nullable(),
            spec("balloon_on", "Balloon payment due", Date)
                .nullable()
                .help("Mortgage insurance and escrow are lines on the payment schedule, like any other part of the payment. The terms do not track them."),
        ],
        Rate => vec![
            spec("effective_on", "Effective on", Date),
            spec("annual_rate", "New annual rate (%)", Text),
            spec("payment", "New principal and interest", Money).nullable(),
            spec("note", "Note", Text).nullable(),
        ],
        Hide | Show | Reopen | Merge => vec![],
    }
}

/// Holdings… : the source (an administrator), and the switch that applies to it.
fn holdings_fields(detail: &Value, admin: bool) -> Vec<Spec> {
    let mut f = vec![];
    if admin {
        f.push(spec("holdings_source", "Holdings", Kind::List(&[])));
    }
    if detail["holdings_source"] == "feed" {
        f.push(spec("balance_true_up", "Keep cash in step with the broker's balance", Kind::Check).help(
            "After each sync, Purser compares the balance the broker reported with this account's cash plus the holdings from the same sync. When they differ by a cent or more (a buy or sell the broker never sent as a transaction, say), it posts one 'Balance adjustment (invested cash)' entry for the difference, which is neither spending nor income. Turning this off stops future adjustments; past ones stay.",
        ));
    }
    if admin && detail["holdings_source"] == "manual" {
        f.push(spec("feed_balance_is_cash", "Feed balance is cash", Kind::Check).help(
            "The feed's balance for this account is its cash (a cash sweep), not the account's total value. When on, each sync compares that balance with the account's transactions and reports drift, like a checking account's.",
        ));
    }
    f
}

/// The account's balance as the close zeroes it: its postings (a brokerage headline adds
/// holdings).
fn postings_balance(detail: &Value) -> String {
    detail["postings_balance"]
        .as_str()
        .or_else(|| detail["balance"].as_str())
        .unwrap_or("0")
        .to_string()
}

/// Closing needs a balancing category: a nonzero balance on an account that is not a loan or a
/// hand-valued asset (those close with a change in value, decision 190).
fn needs_adjustment(detail: &Value) -> bool {
    !matches!(detail["type"].as_str(), Some("property" | "loan"))
        && v::sign(&postings_balance(detail)) != 0
}

enum Control {
    Input(Entity<InputState>),
    Date(Entity<DateField>),
    Choice(Choice),
    Segments(String),
    Check(bool),
}
struct Row {
    spec: Spec,
    control: Control,
    error: Option<String>,
}

#[derive(Clone, Debug)]
struct Request {
    method: &'static str,
    path: String,
    body: Option<Value>,
}

/// What a finished form tells the page: its result in a sentence (nothing to say for a plain
/// edit the page shows), and the account it created, its id and name (Add asset opens it).
pub struct Finished {
    pub said: Option<String>,
    pub created: Option<(String, String)>,
}
impl EventEmitter<Finished> for Options {}

/// A question before a write (A11, L79): the request, the action's name and the words.
struct Asking {
    request: Request,
    purchase: Option<Value>,
    action: String,
    words: String,
    destructive: bool,
}

pub struct Options {
    backend: Backend,
    id: String,
    pub task: Task,
    today: String,
    detail: Value,
    admin: bool,
    /// What the form reads besides the account: the statement cycle, the loan terms, the
    /// waiting merges, the accounts or the categories.
    data: Value,
    categories: Value,
    accounts: Value,
    rows: Vec<Row>,
    built: bool,
    waiting: bool,
    problem: Option<String>,
    /// The preview's result, in sentences, and the exact request it checked.
    result: Vec<String>,
    warning: Option<String>,
    preview: Option<Request>,
    /// "Change the path…" open (Rename).
    show_path: bool,
    /// The rate change being edited (Rate): `None` adds one.
    rate: Option<Value>,
    entries: BTreeSet<usize>,
    bank: BTreeSet<usize>,
    rule: merge::Rule,
    /// A bank account's Reconcile (L134).
    reconcile: Option<reconcile::Reconcile>,
    /// The server is of the release before that sheet: Reconcile is the statement form.
    older: bool,
    asking: Option<Asking>,
    ask_cancel: FocusHandle,
    focus: FocusHandle,
    back: Return,
}

impl Options {
    /// Open `task`'s form for account `id` (empty for Add account and Add asset). `detail` is
    /// the account as the page read it (`Value::Null` to read it here); `admin` whether the
    /// person may change feed settings.
    pub fn new(
        backend: Backend,
        id: String,
        task: Task,
        detail: Value,
        admin: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut back = Return::default();
        back.remember(window, cx);
        let mut this = Self {
            backend,
            id,
            task,
            today: crate::bills::dates::today(),
            detail,
            admin,
            data: Value::Null,
            categories: Value::Null,
            accounts: Value::Null,
            rows: vec![],
            built: false,
            waiting: false,
            problem: None,
            result: vec![],
            warning: None,
            preview: None,
            show_path: false,
            rate: None,
            entries: BTreeSet::new(),
            bank: BTreeSet::new(),
            rule: Default::default(),
            reconcile: None,
            older: false,
            asking: None,
            ask_cancel: cx.focus_handle(),
            focus: cx.focus_handle(),
            back,
        };
        this.load(cx);
        this
    }

    /// Edit this rate change (Rate), or add one with `None`.
    pub fn with_rate(mut self, rate: Option<Value>) -> Self {
        self.rate = rate;
        self
    }

    /// The reads the form needs before its fields are built.
    fn load(&mut self, cx: &mut Context<Self>) {
        let id = self.id.clone();
        let mut reads: Vec<(&'static str, String)> = vec![("clock", "/clock".into())];
        if !id.is_empty() && self.detail.is_null() {
            reads.push(("detail", format!("/accounts/{id}")));
        }
        match self.task {
            Task::Merge => reads.push((
                "data",
                crate::bills::with_query("/merges", &[("account", &id)]),
            )),
            Task::Statement => reads.push(("data", format!("/accounts/{id}/statement-cycle"))),
            Task::Terms => {
                reads.push(("data", format!("/accounts/{id}/loan-terms")));
                reads.push(("categories", "/categories".into()));
            }
            Task::Security => reads.push(("accounts", "/accounts?include_hidden=true".into())),
            Task::Close => reads.push(("categories", "/categories".into())),
            _ => {}
        }
        self.waiting = true;
        let pending = std::rc::Rc::new(std::cell::Cell::new(reads.len()));
        for (key, path) in reads {
            let pending = pending.clone();
            send(
                self.backend.clone(),
                "GET",
                path,
                None,
                cx,
                move |this, r, cx| {
                    match r {
                        Ok(value) => match key {
                            "clock" => {
                                if let Some(t) = value["ledger_today"].as_str() {
                                    this.today = t.to_string();
                                }
                            }
                            "detail" => this.detail = value,
                            "data" if this.task == Task::Merge => {
                                this.data = value
                                    .as_array()
                                    .and_then(|a| a.iter().find(|g| g["account_id"] == this.id))
                                    .cloned()
                                    .unwrap_or_default();
                            }
                            "data" => this.data = value,
                            "categories" => this.categories = value,
                            _ => this.accounts = value,
                        },
                        // A statement cycle the server cannot read leaves the day to type.
                        Err(_) if key == "clock" || this.task == Task::Statement => {}
                        Err(e) => this.problem = Some(e.words),
                    }
                    pending.set(pending.get() - 1);
                    if pending.get() == 0 {
                        this.waiting = false;
                        this.built = false;
                    }
                    cx.notify();
                },
            );
        }
    }

    /// A date field's committed day (tests).
    #[cfg(test)]
    pub fn date_value(&self, key: &str, cx: &App) -> Option<String> {
        self.rows
            .iter()
            .find(|r| r.spec.key == key)
            .and_then(|r| match &r.control {
                Control::Date(d) => d.read(cx).value().map(String::from),
                _ => None,
            })
    }

    fn currency(&self) -> String {
        self.detail["currency"]
            .as_str()
            .unwrap_or("USD")
            .to_string()
    }

    /// The value a field starts with.
    fn initial(&self, s: &Spec) -> String {
        let d = &self.detail;
        let t = &self.data;
        let plain = |x: &Value| plain(x);
        let value = match self.task {
            Task::Add => match s.key {
                "type" => "checking".into(),
                "currency" => "USD".into(),
                _ => String::new(),
            },
            Task::Asset => match s.key {
                "asset_kind" => "house".into(),
                _ => String::new(),
            },
            Task::Rename | Task::Investment | Task::Holdings | Task::Feed => plain(&d[s.key]),
            Task::Type => plain(&d["type"]),
            Task::Threshold | Task::Limit => edit_money(&plain(&d[s.key])),
            Task::Statement => plain(&d[s.key]),
            Task::Security => plain(&d[s.key]),
            Task::AssetDetails => match s.key {
                "asset_kind" => plain(&d["asset"]["kind"]),
                "asset_description" => plain(&d["asset"]["description"]),
                k => plain(&d["asset"][k]),
            },
            Task::Reconcile | Task::Record | Task::Change | Task::Dispose => match s.key {
                "as_of" => self.today.clone(),
                "basis" => "posted".into(),
                "kind" => "revaluation".into(),
                _ => String::new(),
            },
            Task::StartingBalance => "false".into(),
            // The server creates Adjustments when it is missing (the web's default).
            Task::Close => "expenses.adjustments".into(),
            Task::Terms => match s.key {
                "first" | "each" | "lifetime" => plain(&t["adjustable"]["caps"][s.key]),
                "first_change_on" | "every_months" | "index" | "margin" | "floor" => {
                    plain(&t["adjustable"][s.key])
                }
                "rate_type" => if t["adjustable"].is_object() {
                    "adjustable"
                } else {
                    "fixed"
                }
                .into(),
                "kind" if t.is_null() => "other".into(),
                "payment_frequency" if t.is_null() => "monthly".into(),
                "interest_method" if t.is_null() => "monthly".into(),
                "original_amount" | "required_payment" => edit_money(&plain(&t[s.key])),
                "annual_rate" => rate_text(&plain(&t[s.key])),
                k => plain(&t[k]),
            },
            Task::Rate => match (&self.rate, s.key) {
                (Some(r), "payment") => edit_money(&plain(&r["payment"])),
                (Some(r), "annual_rate") => rate_text(&plain(&r["annual_rate"])),
                (Some(r), k) => plain(&r[k]),
                (None, _) => String::new(),
            },
            Task::Hide | Task::Show | Task::Reopen | Task::Merge => String::new(),
        };
        if value.is_empty() && s.kind == Kind::Check {
            return "false".into();
        }
        value
    }

    fn specs(&self) -> Vec<Spec> {
        if self.task == Task::Holdings {
            holdings_fields(&self.detail, self.admin)
        } else {
            fields(self.task, &self.detail)
        }
    }

    /// The choices of a list field.
    fn options(&self, s: &Spec) -> Vec<Opt> {
        match s.kind {
            Kind::List(_) if s.key == "holdings_source" => {
                let feed = crate::accounts::provider_name(
                    self.detail["feed_provider"]
                        .as_str()
                        .filter(|p| !p.is_empty())
                        .unwrap_or("simplefin"),
                );
                vec![
                    Opt::new("feed", format!("from {feed}")),
                    Opt::new("manual", "entered in Purser"),
                ]
            }
            Kind::List(items) => {
                let mut o = Opt::list(items);
                if s.nullable && !items.iter().any(|(k, _)| k.is_empty()) {
                    o.insert(0, Opt::new("", "None"));
                }
                o
            }
            Kind::Property => {
                let mut o = vec![Opt::new("", "None")];
                for a in self.accounts.as_array().into_iter().flatten() {
                    if a["type"] == "property" {
                        o.push(Opt::new(plain(&a["id"]), plain(&a["name"])));
                    }
                }
                o
            }
            Kind::Category => {
                let names = names(&self.categories);
                let mut o = vec![Opt::new("", "None")];
                let current = plain(&self.data["interest_category_id"]);
                let mut found = current.is_empty();
                for c in self.categories.as_array().into_iter().flatten() {
                    if c["type"] == "category_expense" {
                        let id = plain(&c["id"]);
                        found |= id == current;
                        o.push(Opt::new(id, names.with_parents(&plain(&c["path"]))));
                    }
                }
                if !found {
                    o.push(Opt::new(current, "Current category"));
                }
                o
            }
            Kind::Leaf => {
                let names = names(&self.categories);
                let leaves = leaf_paths(&self.categories);
                let mut o = vec![];
                if !leaves.iter().any(|p| p == "expenses.adjustments") {
                    o.push(Opt::new(
                        "expenses.adjustments",
                        "Adjustments (will be created)",
                    ));
                }
                o.extend(
                    leaves
                        .iter()
                        .map(|p| Opt::new(p.clone(), names.with_parents(p))),
                );
                o
            }
            _ => vec![],
        }
    }

    /// Build the form's controls once its reads are in, and put the focus in its first field.
    fn build(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.built = true;
        self.rows.clear();
        if self.task == Task::Reconcile
            && !self.older
            && reconcile::applies(self.detail["type"].as_str().unwrap_or_default())
        {
            self.start_reconcile(window, cx);
            return;
        }
        for s in self.specs() {
            let initial = self.initial(&s);
            let control = match s.kind {
                Kind::Date => {
                    let today = self.today.clone();
                    let label = s.label;
                    let value = (!initial.is_empty()).then_some(initial);
                    let optional = s.optional;
                    let field = cx.new(|cx| {
                        let mut f = DateField::new(label, value, &today, window, cx);
                        // An empty optional date shows nothing: an example would read as a value.
                        if optional {
                            f.placeholder("", window, cx);
                        }
                        f
                    });
                    // A recorded value, a change or a sale is on or before today (the web's `max`).
                    if matches!(
                        self.task,
                        Task::Record | Task::Change | Task::Dispose | Task::Asset
                    ) || s.key == "acquired_on"
                    {
                        let max = Some(self.today.clone());
                        field.update(cx, |f, cx| f.bounds(None, max, window, cx));
                    }
                    Control::Date(field)
                }
                Kind::List(_) | Kind::Property | Kind::Category | Kind::Leaf => {
                    let searchable = matches!(s.kind, Kind::Category | Kind::Leaf);
                    Control::Choice(Choice::new(
                        self.options(&s),
                        &initial,
                        searchable,
                        window,
                        cx,
                        |this: &mut Self, _, _, cx| {
                            this.preview = None;
                            this.result.clear();
                            cx.notify();
                        },
                    ))
                }
                Kind::Segments(_) => Control::Segments(initial),
                Kind::Check => Control::Check(initial == "true"),
                Kind::Money => {
                    // The payment worked out from the terms, as the web's placeholder.
                    let example = if s.key == "required_payment" {
                        edit_money(self.data["initial_required_payment"].as_str().unwrap_or(""))
                    } else {
                        s.placeholder.to_string()
                    };
                    Control::Input(crate::kit::field::money_input(
                        initial, &example, window, cx,
                    ))
                }
                Kind::Text | Kind::Whole => {
                    let placeholder = s.placeholder.to_string();
                    Control::Input(cx.new(|cx| {
                        let mut i = InputState::new(window, cx).placeholder(placeholder);
                        i.set_value(initial, window, cx);
                        i
                    }))
                }
            };
            self.rows.push(Row {
                spec: s,
                control,
                error: None,
            });
        }
        self.focus_first(window, cx);
    }

    fn focus_first(&self, window: &mut Window, cx: &mut Context<Self>) {
        match self
            .rows
            .iter()
            .find(|r| self.shown(&r.spec))
            .map(|r| &r.control)
        {
            Some(Control::Input(i)) => i.update(cx, |s, cx| s.focus(window, cx)),
            Some(Control::Date(d)) => d.update(cx, |f, cx| f.focus(window, cx)),
            Some(Control::Choice(c)) => c.focus(window, cx),
            _ => window.focus(&self.focus, cx),
        }
    }

    /// A field behind a switch shows while the switch is on.
    fn shown(&self, s: &Spec) -> bool {
        match s.hidden_unless {
            None => true,
            Some("path") => self.show_path,
            Some(_) => self.segment("rate_type") == "adjustable",
        }
    }

    fn segment(&self, key: &str) -> String {
        self.rows
            .iter()
            .find(|r| r.spec.key == key)
            .map(|r| match &r.control {
                Control::Segments(s) => s.clone(),
                _ => String::new(),
            })
            .unwrap_or_default()
    }

    fn row_mut(&mut self, key: &str) -> Option<&mut Row> {
        self.rows.iter_mut().find(|r| r.spec.key == key)
    }

    /// Read every shown field into the request's body; a field's problem goes beside it.
    fn body(&mut self, cx: &App) -> Result<Value, ()> {
        let mut body = json!({});
        let mut ok = true;
        let shown: Vec<bool> = self.rows.iter().map(|r| self.shown(&r.spec)).collect();
        for (row, shown) in self.rows.iter_mut().zip(shown) {
            row.error = None;
            if !shown {
                continue;
            }
            let s = row.spec;
            let value = match &row.control {
                Control::Input(i) => Ok(i.read(cx).value().trim().to_string()),
                Control::Date(d) => d.read(cx).current(cx).map(Option::unwrap_or_default),
                Control::Choice(c) => Ok(c.value(cx).unwrap_or_default()),
                Control::Segments(v) => Ok(v.clone()),
                Control::Check(on) => {
                    body[s.key] = json!(on);
                    continue;
                }
            };
            let value = match value {
                Ok(v) => v,
                Err(e) => {
                    row.error = Some(e);
                    ok = false;
                    continue;
                }
            };
            if value.is_empty() {
                if !s.optional && !matches!(s.kind, Kind::List(_) | Kind::Segments(_)) {
                    row.error = Some(format!("Enter {}.", s.label.to_lowercase()));
                    ok = false;
                } else if s.nullable {
                    body[s.key] = Value::Null;
                }
                continue;
            }
            match s.kind {
                Kind::Money => {
                    if let Some(p) = money_problem(&value) {
                        row.error = Some(p.into());
                        ok = false;
                        continue;
                    }
                    body[s.key] = json!(value);
                }
                Kind::Whole => match value.parse::<u32>() {
                    Ok(n) => body[s.key] = json!(n),
                    Err(_) => {
                        row.error = Some("Enter a whole number.".into());
                        ok = false;
                    }
                },
                _ if s.key == "reset" => body[s.key] = json!(value == "true"),
                _ => body[s.key] = json!(value),
            }
        }
        ok.then_some(body).ok_or(())
    }

    /// The request a task sends, with what it asks first; `Err` keeps the sheet open with the
    /// problem beside its field or under the form.
    fn prepare(&mut self, cx: &App) -> Result<(Request, Option<Value>), Option<String>> {
        let task = self.task;
        let mut body = self.body(cx).map_err(|_| None)?;
        let mut purchase = None;
        match task {
            Task::Rename | Task::Investment | Task::Holdings | Task::Feed | Task::Type => {
                changed_only(&mut body, &self.detail);
                if body == json!({}) {
                    return Err(Some("No changes to save.".into()));
                }
            }
            Task::Limit => {
                if body["credit_limit"]
                    .as_str()
                    .is_some_and(|s| v::sign(s) <= 0)
                {
                    self.field_error("credit_limit", "Enter a positive amount such as 10000.00.");
                    return Err(None);
                }
            }
            Task::Statement => {
                if let Some(day) = body["statement_close_day"].as_u64()
                    && !(1..=31).contains(&day)
                {
                    self.field_error("statement_close_day", "Enter a day from 1 to 31.");
                    return Err(None);
                }
            }
            Task::Record => {
                if body["statement_balance"]
                    .as_str()
                    .is_some_and(|s| v::sign(s) < 0)
                {
                    self.field_error(
                        "statement_balance",
                        "Enter the amount as a positive number, such as 198950.00.",
                    );
                    return Err(None);
                }
                body["basis"] = json!("posted");
                body["component"] = json!("balance");
                body["dry_run"] = json!(false);
            }
            Task::Change => {
                if body["amount"].as_str().is_some_and(|s| v::sign(s) == 0) {
                    self.field_error("amount", "Enter an amount other than zero.");
                    return Err(None);
                }
                if is_loan(&self.detail) {
                    body["kind"] = json!("revaluation");
                }
            }
            Task::Add | Task::Asset => {
                if task == Task::Asset {
                    body["currency"] = json!("USD");
                    if let Some(price) = body
                        .as_object_mut()
                        .and_then(|b| b.remove("purchase_price"))
                    {
                        let s = price.as_str().unwrap_or_default().to_string();
                        if v::sign(&s) <= 0 {
                            self.field_error("purchase_price", "Enter a price such as 450000.00.");
                            return Err(None);
                        }
                        let on = body["acquired_on"]
                            .as_str()
                            .unwrap_or(&self.today)
                            .to_string();
                        purchase = Some(
                            json!({"amount": s, "kind": "capital", "as_of": on, "note": "Purchase price"}),
                        );
                    }
                }
            }
            Task::Terms => {
                let adjustable = body["rate_type"] == "adjustable";
                let fields = body.as_object_mut().expect("an object");
                fields.remove("rate_type");
                let mut adj = json!({"caps": {}});
                for key in [
                    "first_change_on",
                    "every_months",
                    "index",
                    "margin",
                    "floor",
                    "first",
                    "each",
                    "lifetime",
                ] {
                    if let Some(value) = fields.remove(key) {
                        if matches!(key, "first" | "each" | "lifetime") {
                            adj["caps"][key] = value;
                        } else {
                            adj[key] = value;
                        }
                    }
                }
                fields.insert(
                    "adjustable".into(),
                    if adjustable { adj } else { Value::Null },
                );
            }
            Task::Close => {
                if !needs_adjustment(&self.detail) {
                    body = json!({});
                }
            }
            Task::Merge => {
                body = merge_body(&self.data, &self.entries, &self.bank).map_err(Some)?;
            }
            _ => {}
        }
        Ok((
            request(
                task,
                &self.id,
                self.detail["type"].as_str().unwrap_or_default(),
                body,
            ),
            purchase,
        ))
    }

    fn field_error(&mut self, key: &str, words: &str) {
        if let Some(r) = self.row_mut(key) {
            r.error = Some(words.into());
        }
    }

    /// Save (or preview): the button at the sheet's foot, and Ctrl+Enter.
    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.waiting || self.asking.is_some() {
            return;
        }
        if let Some(mut r) = self.preview.clone() {
            if let Some(body) = &mut r.body {
                body["dry_run"] = json!(false);
                if r.path == "/merges" {
                    self.approve_merge(body);
                }
            }
            self.execute(r, None, cx);
            return;
        }
        match self.prepare(cx) {
            Ok((r, purchase)) => match question(self.task, r.body.as_ref(), &self.detail) {
                Some((action, words, destructive)) => {
                    self.asking = Some(Asking {
                        request: r,
                        purchase,
                        action,
                        words,
                        destructive,
                    });
                    window.focus(&self.ask_cancel, cx);
                    cx.notify();
                }
                None => self.execute(r, purchase, cx),
            },
            Err(problem) => {
                self.problem = problem;
                cx.notify();
            }
        }
    }

    /// Close the sheet without saving; the focus goes back where it was.
    pub fn cancel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.asking.take().is_some() {
            cx.notify();
            return;
        }
        let fallback = self.focus.clone();
        self.back.restore(&fallback, window, cx);
        cx.emit(Finished {
            said: None,
            created: None,
        });
    }

    /// Give the focus back when the sheet closes after its change was made (`fallback`: the
    /// page's own). The server's answer comes without a window, so the page that shows the sheet
    /// calls this; without it the focus stays in the sheet that is gone and no key works.
    pub fn give_focus_back(
        &mut self,
        fallback: &FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.focus.contains_focused(window, cx) || window.focused(cx).is_none() {
            self.back.restore(fallback, window, cx);
        }
    }

    fn finish(
        &mut self,
        said: Option<String>,
        created: Option<(String, String)>,
        cx: &mut Context<Self>,
    ) {
        crate::reads::refresh("/accounts", cx);
        cx.emit(Finished { said, created });
    }

    fn execute(&mut self, r: Request, purchase: Option<Value>, cx: &mut Context<Self>) {
        if self.waiting {
            return;
        }
        let task = self.task;
        self.waiting = true;
        self.problem = None;
        let preview = r.body.as_ref().is_some_and(|b| b["dry_run"] == true);
        send(
            self.backend.clone(),
            r.method,
            r.path.clone(),
            r.body.clone(),
            cx,
            move |this, result, cx| {
                this.waiting = false;
                let value = match result {
                    Err(e) => {
                        this.problem = Some(match e.net.as_deref() {
                            Some(net) => crate::kit::notice::error_sentence(net).0,
                            None => e.words,
                        });
                        cx.notify();
                        return;
                    }
                    Ok(v) => v,
                };
                if task == Task::Merge
                    && preview
                    && r.path == "/merges"
                    && (value["dry_run"] != true
                        || value["account_id"] != this.id
                        || value["entries"].as_array().is_none_or(Vec::is_empty))
                {
                    this.problem = Some("The server returned an incomplete match preview. Check your selection and preview again.".into());
                    cx.notify();
                    return;
                }
                let currency = this.currency();
                if preview {
                    this.result = previewed(task, &value, &currency);
                    this.warning = (task == Task::Dispose
                        && value["value_before"].as_str().is_some()
                        && value["value_before"] == this.detail["balance"])
                        .then(|| {
                            "No proceeds are recorded, so its whole value is written off.".into()
                        });
                    this.preview = Some(r);
                    if task == Task::Merge {
                        this.preview_rule(false, cx);
                    }
                    cx.notify();
                    return;
                }
                if task == Task::Merge {
                    for path in [
                        "/merges",
                        "/transactions",
                        "/suggestions",
                        "/attention/summary",
                    ] {
                        crate::reads::refresh(path, cx);
                    }
                }
                let said = said(task, &value, &this.detail, r.method == "DELETE");
                let created = matches!(task, Task::Add | Task::Asset)
                    .then(|| {
                        let id = value["id"].as_str()?.to_string();
                        Some((id, value["name"].as_str().unwrap_or_default().to_string()))
                    })
                    .flatten();
                match (purchase, created.clone()) {
                    (Some(body), Some(made)) => {
                        let id = made.0.clone();
                        this.waiting = true;
                        send(
                            this.backend.clone(),
                            "POST",
                            format!("/accounts/{id}/value-changes"),
                            Some(body),
                            cx,
                            move |this, res, cx| {
                                this.waiting = false;
                                match res {
                                    Ok(_) => this.finish(said, Some(made), cx),
                                    Err(e) => {
                                        // The web's words: the asset exists; its price did not land.
                                        this.finish(
                                            Some(format!(
                                                "The asset was created, but its purchase price was not recorded: {}. Record it from the asset's page.",
                                                e.words.trim_end_matches('.')
                                            )),
                                            Some(made),
                                            cx,
                                        );
                                    }
                                }
                            },
                        );
                    }
                    _ => this.finish(said, created, cx),
                }
            },
        );
        cx.notify();
    }

    /// Delete the loan terms or the rate change being edited, after the question.
    fn delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (path, words, action) = match self.task {
            Task::Terms => (
                format!("/accounts/{}/loan-terms", self.id),
                "Delete these loan terms and rate changes?".to_string(),
                "Delete terms",
            ),
            Task::Rate => {
                let Some(on) = self.rate.as_ref().and_then(|r| r["effective_on"].as_str()) else {
                    return;
                };
                (
                    crate::bills::with_query(
                        &format!("/accounts/{}/loan-terms/rates", self.id),
                        &[("effective_on", on)],
                    ),
                    format!("Delete the rate change from {}?", v::date(on)),
                    "Delete rate change",
                )
            }
            _ => return,
        };
        self.asking = Some(Asking {
            request: Request {
                method: "DELETE",
                path,
                body: None,
            },
            purchase: None,
            action: action.into(),
            words,
            destructive: true,
        });
        window.focus(&self.ask_cancel, cx);
        cx.notify();
    }

    /// Clear the minimum balance or the credit limit, or the statement day (the web's Clear).
    fn clear(&mut self, cx: &mut Context<Self>) {
        let key = match self.task {
            Task::Threshold => "min_balance",
            Task::Limit => "credit_limit",
            Task::Statement => "statement_close_day",
            _ => return,
        };
        let r = Request {
            method: "PATCH",
            path: format!("/accounts/{}", self.id),
            body: Some(json!({ key: null })),
        };
        self.execute(r, None, cx);
    }
}

/// An amount as the person edits it: the server's four places trimmed to two where they are
/// zeros ("1700.0000" → "1700.00"), as the web's `moneyEditText`.
fn edit_money(s: &str) -> String {
    let s = s.trim();
    let Some((int, frac)) = s.split_once('.') else {
        return s.to_string();
    };
    let trimmed = frac.trim_end_matches('0');
    let frac = if trimmed.len() < 2 {
        &frac[..2.min(frac.len())]
    } else {
        trimmed
    };
    format!("{int}.{frac:0<2}")
}

fn plain(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        Value::Bool(b) => b.to_string(),
        _ => String::new(),
    }
}

fn names(categories: &Value) -> v::Names {
    v::Names::new(
        categories
            .as_array()
            .into_iter()
            .flatten()
            .map(|c| (plain(&c["path"]), plain(&c["name"]))),
    )
}

/// Leaf categories: only those can carry postings (a path that is nobody's prefix).
fn leaf_paths(categories: &Value) -> Vec<String> {
    let paths: Vec<String> = categories
        .as_array()
        .into_iter()
        .flatten()
        .map(|c| plain(&c["path"]))
        .filter(|p| !p.is_empty())
        .collect();
    paths
        .iter()
        .filter(|p| {
            !paths
                .iter()
                .any(|o| o != *p && o.starts_with(&format!("{p}.")))
        })
        .cloned()
        .collect()
}

fn request(task: Task, id: &str, kind: &str, mut body: Value) -> Request {
    use Task::*;
    let base = format!("/accounts/{id}");
    let (method, path) = match task {
        Asset | Add => {
            if task == Asset {
                body["type"] = json!("property");
                if body["path"].is_null() {
                    body["path"] = json!(asset_path(body["name"].as_str().unwrap_or_default()));
                }
            }
            ("POST", "/accounts".to_string())
        }
        Hide | Show => {
            body = json!({"hidden": task == Hide});
            ("PATCH", base)
        }
        StartingBalance => ("POST", format!("{base}/starting-balance")),
        Close => ("POST", format!("{base}/close")),
        Reopen => ("POST", format!("{base}/reopen")),
        Reconcile => {
            body["component"] = json!(if kind == "brokerage" {
                "cash"
            } else {
                "balance"
            });
            ("POST", format!("{base}/reconcile"))
        }
        Record => ("POST", format!("{base}/reconcile")),
        Merge => {
            body["account"] = json!(id);
            ("POST", "/merges".into())
        }
        Dispose => ("POST", format!("{base}/dispose")),
        Change => ("POST", format!("{base}/value-changes")),
        Terms => ("PUT", format!("{base}/loan-terms")),
        Rate => ("POST", format!("{base}/loan-terms/rates")),
        _ => ("PATCH", base),
    };
    if task.preview() {
        body["dry_run"] = json!(true);
    }
    Request {
        method,
        path,
        body: (task != Reopen).then_some(body),
    }
}

/// An ltree label for a name: "Main Street House" → "assets.main_street_house" (the web's
/// `assetPathFor`).
pub fn asset_path(name: &str) -> String {
    let slug = name
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("_")
        .to_ascii_lowercase();
    let slug = if slug.is_empty() {
        "asset"
    } else {
        &slug[..slug.len().min(60)]
    };
    format!("assets.{slug}")
}

/// The question a change asks before it is saved, in the web's words (`AccountHeader.tsx`),
/// the action's name for its button and whether it is destructive: switching where a brokerage
/// account's holdings come from, and flipping the sign of what the bank sends (A11).
fn question(task: Task, body: Option<&Value>, detail: &Value) -> Option<(String, String, bool)> {
    let body = body?;
    let _ = task;
    let feed = match detail["feed_provider"].as_str() {
        Some(p) if !p.is_empty() => crate::accounts::provider_name(p),
        _ => crate::accounts::provider_name("simplefin"),
    };
    match body["holdings_source"].as_str() {
        Some("manual") => {
            return Some((
                "Enter holdings in Purser".into(),
                format!(
                    "Enter this account's holdings in Purser? Its {feed} snapshots stay as history, and {feed} no longer records holdings for it; its cash still syncs. Market data prices the holdings you enter."
                ),
                false,
            ));
        }
        Some("feed") => {
            return Some((
                format!("Take holdings from {feed}"),
                format!(
                    "Take this account's holdings from {feed} again? The holdings entered in Purser stay in effect until the first sync after this switch, which replaces them from its date: a position {feed} does not report ends there. The positions stay, read-only."
                ),
                false,
            ));
        }
        _ => {}
    }
    match body["feed_invert"].as_bool() {
        Some(true) => Some((
            "Flip the sign".into(),
            "Flip the sign of every transaction the bank sends for this account from now on? Transactions already here keep their sign.".into(),
            false,
        )),
        Some(false) => Some((
            "Stop flipping the sign".into(),
            "Stop flipping the sign of this account's transactions from now on? Transactions already here keep their sign.".into(),
            false,
        )),
        None => None,
    }
}

/// A PATCH containing an unchanged feed property still requires the admin scope: send only
/// what changed.
fn changed_only(body: &mut Value, detail: &Value) {
    if let Some(fields) = body.as_object_mut() {
        fields.retain(|key, value| {
            let old = &detail[key];
            !(old == value || (old.is_null() && value == ""))
        });
    }
}

/// A preview's result, in sentences (the web's words where it has them).
fn previewed(task: Task, r: &Value, currency: &str) -> Vec<String> {
    let money = |k: &str| v::money(r[k].as_str(), currency);
    let signed = |k: &str| v::money_signed(r[k].as_str().unwrap_or("0"), currency);
    let mut lines = vec![];
    match task {
        Task::Dispose => {
            lines.push(format!(
                "Left on the asset on {}: {}, posted as a change in value of {}.",
                v::date_opt(r["as_of"].as_str()),
                money("value_before"),
                signed("closing_change")
            ));
            let gain = r["gain"].as_str().unwrap_or("0");
            lines.push(format!(
                "Total {}: {}",
                if v::sign(gain) < 0 { "loss" } else { "gain" },
                v::money_signed(gain, currency)
            ));
        }
        Task::Reconcile => {
            let adjustment = r["adjustment"].as_str().unwrap_or("0");
            lines.push(if v::sign(adjustment) == 0 {
                format!(
                    "The register already matches {} on {}; nothing would be posted.",
                    money("statement_balance"),
                    v::date_opt(r["as_of"].as_str())
                )
            } else {
                format!(
                    "The register shows {} on {}. Reconciling posts an adjustment of {} to {}.",
                    money("ledger_balance"),
                    v::date_opt(r["as_of"].as_str()),
                    v::money_signed(adjustment, currency),
                    r["category"]
                        .as_str()
                        .map(v::path_leaf)
                        .unwrap_or_else(|| "Reconciliation adjustments".into())
                )
            });
            if let Some(n) = r["rows_cleared"].as_u64() {
                lines.push(format!(
                    "{} would be marked cleared.",
                    v::plural(n as i64, "row", "rows")
                ));
            }
        }
        Task::StartingBalance => {
            let amount = r["amount"].as_str().unwrap_or("0");
            lines.push(format!(
                "The bank reported {} on {}. The starting balance on {} would be {}.",
                money("bank_balance"),
                v::date_opt(r["bank_balance_date"].as_str()),
                v::date_opt(r["entry_date"].as_str()),
                v::money(Some(amount), currency)
            ));
        }
        Task::Merge => {
            let n = r["entries"].as_array().map_or(0, Vec::len);
            let count = r["rows"].as_array().map_or(0, Vec::len);
            if r["kind"] == "kept" {
                lines.push(format!("{} stay as recorded without waiting for a bank transaction. Undo Keep in the split editor reverses it.", v::plural(n as i64, "split entry", "split entries")));
            } else if n > 0 {
                lines.push(format!(
                    "{} become the record for {}. The entries leave this register.",
                    v::plural(count as i64, "bank transaction", "bank transactions"),
                    v::plural(n as i64, "split entry", "split entries")
                ));
            }
        }
        _ => {}
    }
    lines
}

/// What a finished write says, in the web's words (`AssetPanel.tsx` and its kin); `None` where
/// the page itself shows the change (a new name, the hidden badge).
fn said(task: Task, r: &Value, detail: &Value, deleted: bool) -> Option<String> {
    let currency = detail["currency"].as_str().unwrap_or("USD");
    let loan = is_loan(detail);
    Some(match task {
        Task::Record => {
            let adjustment = r["adjustment"].as_str().unwrap_or("0");
            if v::sign(adjustment) != 0 {
                format!(
                    "{} set: a change of {} on {}.",
                    if loan { "Balance" } else { "Value" },
                    v::money_signed(adjustment, currency),
                    v::date_opt(r["as_of"].as_str())
                )
            } else {
                format!(
                    "The {} already matched; nothing was posted.",
                    if loan { "balance" } else { "value" }
                )
            }
        }
        Task::Change => format!(
            "Recorded. {} now {}.",
            if loan { "Balance" } else { "Value" },
            v::money(r["balance"].as_str(), currency)
        ),
        Task::AssetDetails => "Details saved.".into(),
        Task::Dispose => {
            let gain = r["gain"].as_str().unwrap_or("0");
            format!(
                "Closed on {}. Total {}: {}.",
                v::date_opt(r["as_of"].as_str()),
                if v::sign(gain) < 0 { "loss" } else { "gain" },
                v::money_signed(gain, currency)
            )
        }
        Task::Reconcile => reconciled(r, currency),
        Task::StartingBalance => format!(
            "Starting balance set: {} on {}.",
            v::money(r["amount"].as_str(), currency),
            v::date_opt(r["entry_date"].as_str())
        ),
        Task::Merge if r["kind"] == "kept" => "Kept as recorded.".into(),
        Task::Merge => "Matched.".into(),
        Task::Terms if deleted => "Loan terms deleted.".into(),
        Task::Terms => "Loan terms saved.".into(),
        Task::Rate if deleted => "Rate change deleted.".into(),
        Task::Rate => "Rate change saved.".into(),
        Task::Close => "Account closed.".into(),
        Task::Threshold
        | Task::Limit
        | Task::Statement
        | Task::Investment
        | Task::Holdings
        | Task::Feed
        | Task::Security
        | Task::Type => "Saved.".into(),
        _ => return None,
    })
}

/// A finished reconcile through the statement form (a brokerage's cash, a server of the release
/// before): the adjustment, if one was posted; then the rows it marked. The sheet that ticks
/// transactions has the web dialog's words (`reconcile::result_words`).
fn reconciled(r: &Value, currency: &str) -> String {
    let adjustment = r["adjustment"].as_str().unwrap_or("0");
    let mut s = if v::sign(adjustment) == 0 {
        "Reconciled: the register already matched the statement.".to_string()
    } else {
        format!(
            "Reconciled: an adjustment of {} on {}.",
            v::money_signed(adjustment, currency),
            v::date_opt(r["as_of"].as_str())
        )
    };
    if let Some(n) = r["rows_cleared"].as_u64().filter(|n| *n > 0) {
        s.push_str(&format!(
            " {} marked cleared.",
            v::plural(n as i64, "row", "rows")
        ));
    }
    s
}

// ---- Drawing -----------------------------------------------------------------------------------

impl Options {
    fn control(&self, row: &Row, ix: usize, cx: &mut Context<Self>) -> AnyElement {
        let s = row.spec;
        let id = format!("account-field-{}", s.key);
        match &row.control {
            Control::Input(i) => text_input(id, s.label, i).into_any_element(),
            Control::Date(d) => tag(id, d.clone()).w_full().into_any_element(),
            Control::Choice(c) => tag(id.clone(), c.element(id, s.label, self.waiting))
                .w_full()
                .into_any_element(),
            Control::Segments(current) => {
                let Kind::Segments(options) = s.kind else {
                    unreachable!()
                };
                crate::kit::field::segmented(
                    &id,
                    s.label,
                    options,
                    current,
                    cx,
                    move |this: &mut Self, key, _, cx| {
                        if let Some(Row {
                            control: Control::Segments(v),
                            ..
                        }) = this.rows.get_mut(ix)
                        {
                            *v = key.to_string();
                        }
                        this.preview = None;
                        this.result.clear();
                        cx.notify();
                    },
                )
                .into_any_element()
            }
            Control::Check(on) => tag(
                id.clone(),
                Checkbox::new(gpui::SharedString::from(id))
                    .label(s.label)
                    .checked(*on)
                    .on_press(ui::pressed(cx, move |this, _, cx| {
                        if let Some(Row {
                            control: Control::Check(v),
                            ..
                        }) = this.rows.get_mut(ix)
                        {
                            *v = !*v;
                        }
                        cx.notify();
                    })),
            )
            .into_any_element(),
        }
    }

    /// The words and buttons a task shows above its fields.
    fn lead(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut out: Vec<AnyElement> = vec![];
        let d = &self.detail;
        let currency = self.currency();
        let mut say = |s: String| out.push(note(s, cx).into_any_element());
        match self.task {
            Task::Statement => {
                say(match d["statement_close_day"].as_u64() {
                    Some(n) => format!("The statement closes on day {n}."),
                    None => "No closing day set.".into(),
                });
                if let Some(s) = self.data["suggestion_detail"].as_str() {
                    say(format!("Suggestion: {s}."));
                }
            }
            Task::Close => {
                let balance = postings_balance(d);
                say(format!(
                    "Live balance: {}",
                    v::money(Some(&balance), &currency)
                ));
                if v::sign(&balance) != 0 {
                    match d["type"].as_str() {
                        Some("loan") => say("Closing today posts this as a change in its balance, so the loan closes at zero.".into()),
                        Some("property") => say("Closing today posts this as a change in value, so the asset closes at zero. To close on a sale date, use Sell or dispose… instead.".into()),
                        _ => {}
                    }
                }
            }
            Task::Dispose => say("First record the sale's money as transfers out of this asset (the deposit of the proceeds, a loan payoff), in those accounts' registers. Whatever is left then is the rest of its change in value, and the account closes at zero.".into()),
            Task::Reconcile if d["type"] == "brokerage" => {
                say("Use the statement's cash balance only. Securities will not change.".into())
            }
            Task::Reconcile if d["type"] == "credit_card" => say(
                "Enter the amount owed as a positive number, or a credit balance as a negative number.".into(),
            ),
            Task::Reconcile => say("Use the balance shown on your statement. Preview shows the adjustment and the rows that would be marked cleared.".into()),
            Task::StartingBalance => say("The bank's last reported balance sets an opening entry before the earliest transaction. Review the preview before saving.".into()),
            _ => {}
        }
        out
    }

    /// The words and buttons a task shows under its fields.
    fn tail(&self, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut out: Vec<AnyElement> = vec![];
        let d = &self.detail;
        let currency = self.currency();
        match self.task {
            Task::Rename => {
                let label = if self.show_path {
                    "Keep the path"
                } else {
                    "Change the path…"
                };
                out.push(
                    div().flex().child(tag(
                        "rename-path",
                        controls::button("rename-path", label, ButtonKind::Quiet).on_press(
                            ui::pressed(cx, |this, _, cx| {
                                this.show_path = !this.show_path;
                                cx.notify();
                            }),
                        ),
                    ))
                    .into_any_element(),
                );
            }
            Task::Threshold | Task::Limit if !d[self.rows[0].spec.key].is_null() => {
                out.push(self.clear_button(cx));
            }
            Task::Statement => {
                let current = d["statement_close_day"].as_u64();
                let mut row = div().flex().flex_wrap().gap_2();
                if let Some(n) = self.data["suggested_close_day"].as_u64()
                    && Some(n) != current
                {
                    row = row.child(tag(
                        "statement-suggested",
                        controls::button(
                            "statement-suggested",
                            format!("Use suggested day {n}"),
                            ButtonKind::Standard,
                        )
                        .on_press(ui::pressed(cx, move |this, w, cx| {
                            if let Some(Row {
                                control: Control::Input(i),
                                ..
                            }) = this.rows.first()
                            {
                                i.update(cx, |s, cx| s.set_value(n.to_string(), w, cx));
                            }
                            cx.notify();
                        })),
                    ));
                }
                if current.is_some() {
                    row = row.child(self.clear_button(cx));
                }
                out.push(row.into_any_element());
            }
            Task::Close if needs_adjustment(d) => {
                let balance = postings_balance(d);
                let negated = crate::money::Amount::parse(&balance)
                    .map(|a| a.negated().display_in(&currency))
                    .unwrap_or_default();
                out.push(
                    note(
                        format!(
                            "Purser will post a final balancing transaction of {negated} to this category."
                        ),
                        cx,
                    )
                    .into_any_element(),
                );
            }
            Task::Terms if !self.data.is_null() => out.extend(self.rate_list(window, cx)),
            Task::Rate if self.rate.is_some() => {
                out.push(
                    tag(
                        "rate-delete",
                        controls::button("rate-delete", "Delete rate change…", ButtonKind::Destructive)
                            .on_press(ui::pressed(cx, |this, w, cx| this.delete(w, cx))),
                    )
                    .into_any_element(),
                );
            }
            Task::Asset => out.push(note("The purchase price is recorded as money put in on the purchase date. Record its value later from the asset's page (an appraisal or an estimate); the difference counts as a change in value.", cx).into_any_element()),
            Task::Record => out.push(note(if is_loan(d) {
                "The amount owed, as the lender's statement shows it. Purser posts the difference from the register on that date. Enter balances oldest first: an entry on a date shifts every later day."
            } else {
                "Purser posts the difference from the value on that date as a change in value. Enter values oldest first: an entry on a date shifts every later day."
            }, cx).into_any_element()),
            Task::Change => out.push(note(if is_loan(d) {
                "Positive when the amount owed fell, negative when it grew (interest, a fee, a draw). A payment from a tracked account is a transfer to this loan in that account's register."
            } else {
                "Positive when it gained value, negative when it lost value. Money put in is a purchase or an improvement no tracked account paid; one paid from a tracked account is a transfer to this asset in that account's register."
            }, cx).into_any_element()),
            _ => {}
        }
        out
    }

    fn clear_button(&self, cx: &mut Context<Self>) -> AnyElement {
        tag(
            "options-clear",
            controls::button("options-clear", "Clear", ButtonKind::Standard)
                .disabled(self.waiting)
                .on_press(ui::pressed(cx, |this, _, cx| this.clear(cx))),
        )
        .into_any_element()
    }

    /// The terms' rate periods (the web's list under the rate): each with Edit, and "+ Rate
    /// change"; the first period is the original rate, edited in the terms themselves.
    fn rate_list(&self, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let currency = self.currency();
        let mut out: Vec<AnyElement> = vec![];
        let rates = self.data["rates"].as_array().cloned().unwrap_or_default();
        let rows: Vec<crate::kit::table::Row> = rates
            .iter()
            .enumerate()
            .map(|(i, r)| {
                let from = v::date_opt(r["effective_on"].as_str());
                let rate = percent(&plain(&r["annual_rate"]));
                let payment = r["payment"]
                    .as_str()
                    .map(|p| v::money(Some(p), &currency))
                    .unwrap_or_default();
                let mut row =
                    crate::kit::table::Row::item(format!("rate-{i}"), format!("{from}, {rate}"))
                        .cell(from.clone())
                        .cell(rate)
                        .cell(payment);
                if i > 0 {
                    let r = r.clone();
                    row = row.end(
                        controls::button(format!("rate-edit-{i}"), "Edit…", ButtonKind::Quiet)
                            .accessibility_label(format!("Edit rate from {from}"))
                            .on_press(ui::pressed(cx, move |this, _, cx| {
                                this.rate = Some(r.clone());
                                this.task = Task::Rate;
                                this.reopen(cx);
                            })),
                    );
                }
                row
            })
            .collect();
        if !rows.is_empty() {
            out.push(
                div()
                    .id("rate-periods")
                    .child(
                        crate::kit::table::Table::new(
                            "rate-periods",
                            "Rate periods",
                            vec![
                                crate::kit::table::Column::date("from", "From"),
                                crate::kit::table::Column::fill("rate", "Rate"),
                                crate::kit::table::Column::amount("payment", "Payment"),
                            ],
                        )
                        .rows(rows)
                        .end_width(gpui::rems(4.))
                        .render(window, cx),
                    )
                    .into_any_element(),
            );
        }
        out.push(
            div()
                .flex()
                .flex_wrap()
                .gap_2()
                .child(tag(
                    "rate-add",
                    controls::button("rate-add", "Add rate change…", ButtonKind::Standard)
                        .on_press(ui::pressed(cx, |this, _, cx| {
                            this.rate = None;
                            this.task = Task::Rate;
                            this.reopen(cx);
                        })),
                ))
                .child(tag(
                    "terms-delete",
                    controls::button("terms-delete", "Delete terms…", ButtonKind::Destructive)
                        .on_press(ui::pressed(cx, |this, w, cx| this.delete(w, cx))),
                ))
                .into_any_element(),
        );
        out
    }

    /// Switch the sheet to another task of the same account (Loan terms ↔ a rate change).
    fn reopen(&mut self, cx: &mut Context<Self>) {
        self.rows.clear();
        self.problem = None;
        self.result.clear();
        self.preview = None;
        self.asking = None;
        self.data = Value::Null;
        self.load(cx);
    }
}

/// A rate as a person edits it: "3.2500" → "3.25".
fn rate_text(rate: &str) -> String {
    percent(rate).trim_end_matches('%').to_string()
}

/// A rate as the web writes it: trailing zeros dropped, a per cent sign ("3.25%").
pub fn percent(rate: &str) -> String {
    let r = if rate.contains('.') {
        rate.trim_end_matches('0').trim_end_matches('.')
    } else {
        rate
    };
    format!("{r}%")
}

impl Render for Options {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.waiting && !self.built {
            self.build(window, cx);
        }
        if self.reconcile.is_some() {
            return self.reconcile_sheet(window, cx);
        }
        let title = self.task.title(&self.detail);
        let name = plain(&self.detail["name"]);
        let mut sheet = Sheet::new("account-sheet", title.clone())
            .buttons("options")
            .focus(&self.focus)
            .width(px(420.))
            .over_page();
        if !name.is_empty() {
            sheet = sheet.context(name);
        }
        if self.waiting && !self.built {
            sheet = sheet.child(note("Loading…", cx));
        } else {
            for el in self.lead(cx) {
                sheet = sheet.child(el);
            }
            if self.task == Task::Merge {
                sheet = sheet.child(self.merge_picker(cx));
            }
            if self.preview.is_none() {
                for (ix, row) in self.rows.iter().enumerate() {
                    if !self.shown(&row.spec) {
                        continue;
                    }
                    let mut f = Field::new(
                        format!("account-field-{}-box", row.spec.key),
                        row.spec.label,
                    )
                    .error(row.error.clone());
                    if row.spec.optional && row.spec.kind != Kind::Check {
                        f = f.optional();
                    }
                    if !row.spec.help.is_empty() {
                        f = f.help(row.spec.help);
                    }
                    // A box carries its own words beside it.
                    if row.spec.kind == Kind::Check {
                        f = Field::new(format!("account-field-{}-box", row.spec.key), "")
                            .help(row.spec.help);
                    }
                    sheet = sheet.child(f.child(self.control(row, ix, cx)));
                }
                for el in self.tail(window, cx) {
                    sheet = sheet.child(el);
                }
            }
        }
        for line in &self.result {
            sheet = sheet.child(
                div()
                    .id(gpui::SharedString::from(format!(
                        "options-result-{}",
                        line.len()
                    )))
                    .role(gpui::Role::Status)
                    .aria_label(line.clone())
                    .child(line.clone()),
            );
        }
        if let Some(w) = &self.warning {
            sheet = sheet.child(crate::kit::notice::Notice::warning(
                "options-warning",
                w.clone(),
            ));
        }
        if self.task == Task::Merge && self.preview.is_some() {
            sheet = sheet.child(self.rule_view(cx));
        }
        if self.preview.is_some() {
            sheet = sheet.note(
                tag(
                    "options-edit",
                    controls::button("options-edit", "Edit", ButtonKind::Standard).on_press(
                        ui::pressed(cx, |this, _, cx| {
                            this.preview = None;
                            this.rule = Default::default();
                            this.problem = None;
                            this.warning = None;
                            this.result.clear();
                            cx.notify();
                        }),
                    ),
                )
                .into_any_element(),
            );
        }
        let caption = self.caption();
        let can_save = !(self.task == Task::Merge
            && self.preview.is_none()
            && (self.entries.is_empty() || self.bank.is_empty()));
        let inputs: Vec<FocusHandle> = self
            .rows
            .iter()
            .filter(|r| self.shown(&r.spec))
            .filter_map(|r| match &r.control {
                Control::Input(i) => Some(i.read(cx).focus_handle(cx)),
                _ => None,
            })
            .collect();
        sheet = sheet
            .next_on_enter(inputs)
            .error(self.problem.clone())
            .save(caption, can_save && self.built, self.waiting)
            .destructive(
                self.task == Task::Close || (self.task == Task::Dispose && self.preview.is_some()),
            )
            .on_save(ui::pressed(cx, |this, w, cx| this.save(w, cx)))
            .on_cancel(ui::pressed(cx, |this, w, cx| this.cancel(w, cx)));
        let sheet = sheet.render(cx);
        match &self.asking {
            None => sheet.into_any_element(),
            Some(a) => div()
                .id("account-sheet-asking")
                .absolute()
                .inset_0()
                .child(sheet)
                .child(
                    crate::kit::dialog::Confirm::new("options-question", a.words.clone())
                        .action(a.action.clone(), a.destructive)
                        .cancel_focus(&self.ask_cancel)
                        .on_answer(cx, |this, yes, _, cx| {
                            let asked = this.asking.take();
                            if yes && let Some(a) = asked {
                                this.execute(a.request, a.purchase, cx);
                            }
                            cx.notify();
                        })
                        .render(cx),
                )
                .into_any_element(),
        }
    }
}

impl Options {
    /// The sheet's main button: the task's own name, "Preview" before a preview.
    fn caption(&self) -> String {
        let d = &self.detail;
        if self
            .preview
            .as_ref()
            .is_some_and(|r| r.path == "/merges/keep")
        {
            return "Keep selected entries".into();
        }
        if self.preview.is_some() {
            return match self.task {
                Task::Dispose => "Close asset".into(),
                Task::Merge => "Match".into(),
                Task::Reconcile => "Reconcile".into(),
                _ => "Save".into(),
            };
        }
        if self.task.preview() {
            return "Preview".into();
        }
        match self.task {
            Task::Add => "Add account".into(),
            Task::Asset => "Add asset".into(),
            Task::Record if is_loan(d) => "Save balance".into(),
            Task::Record => "Save value".into(),
            Task::Change => "Save change".into(),
            Task::AssetDetails => "Save details".into(),
            Task::Terms => "Save terms".into(),
            Task::Rate => "Save rate change".into(),
            Task::Close => "Close account".into(),
            _ => "Save".into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_menu_follows_the_web() {
        let names = |d: Value, admin: bool| -> Vec<String> {
            menu(&d, admin)
                .into_iter()
                .map(|i| i.label.to_string())
                .collect()
        };
        assert_eq!(
            names(
                json!({"type": "checking", "min_balance": null, "closed_at": null, "hidden_at": null, "feed_provider": null}),
                false
            ),
            [
                "Rename…",
                "Account type…",
                "Set minimum balance…",
                "Reconcile…",
                "Match split entries…",
                "Hide",
                "Close account…"
            ]
        );
        let card = names(
            json!({"type": "credit_card", "credit_limit": "5000", "feed_provider": "simplefin", "hidden_at": "x", "closed_at": null}),
            true,
        );
        assert!(card.contains(&"Change credit limit…".into()));
        assert!(card.contains(&"Statement closing day…".into()));
        assert!(card.contains(&"Bank feed settings…".into()));
        assert!(card.contains(&"Unhide".into()));
        // Bank feed settings only for an administrator, as the web.
        let card = names(
            json!({"type": "credit_card", "feed_provider": "simplefin", "closed_at": null}),
            false,
        );
        assert!(!card.contains(&"Bank feed settings…".into()));
        assert_eq!(
            names(json!({"type": "loan", "closed_at": "2026-01-01"}), true),
            ["Reopen…"]
        );
        let loan = names(json!({"type": "loan", "closed_at": null}), false);
        assert!(loan.contains(&"Loan terms…".into()));
        assert!(!loan.contains(&"Account type…".into()));
        let menu = menu(&json!({"type": "savings", "closed_at": null}), false);
        assert!(menu.last().unwrap().destructive);
        assert_eq!(menu[0].key.as_deref(), Some("F2"));
    }

    #[test]
    fn requests_keep_decimal_strings_and_record_posts_a_reconcile() {
        let r = request(
            Task::Reconcile,
            "broker",
            "brokerage",
            json!({"statement_balance": "42.0300", "as_of": "2026-11-02"}),
        );
        assert_eq!(r.path, "/accounts/broker/reconcile");
        assert_eq!(
            r.body,
            Some(
                json!({"as_of": "2026-11-02", "statement_balance": "42.0300", "component": "cash", "dry_run": true})
            )
        );
        let r = request(
            Task::Record,
            "loan",
            "loan",
            json!({"statement_balance": "198950.00"}),
        );
        assert_eq!(r.path, "/accounts/loan/reconcile");
        assert_eq!(r.body.unwrap()["dry_run"], Value::Null);
        let r = request(Task::Asset, "", "", json!({"name": "Main Street House"}));
        assert_eq!(r.body.unwrap()["path"], "assets.main_street_house");
        assert!(request(Task::Reopen, "a", "", json!({})).body.is_none());
    }

    #[test]
    fn results_read_as_the_webs_sentences() {
        let loan = json!({"type": "loan", "currency": "USD"});
        let home = json!({"type": "property", "currency": "USD"});
        assert_eq!(
            said(
                Task::Record,
                &json!({"adjustment": "-120.5000", "as_of": "2026-12-24"}),
                &loan,
                false
            )
            .unwrap(),
            "Balance set: a change of -$120.50 on Dec 24, 2026."
        );
        assert_eq!(
            said(Task::Record, &json!({"adjustment": "0"}), &home, false).unwrap(),
            "The value already matched; nothing was posted."
        );
        assert_eq!(
            said(
                Task::Change,
                &json!({"balance": "462500.0000"}),
                &home,
                false
            )
            .unwrap(),
            "Recorded. Value now $462,500.00."
        );
        assert_eq!(
            said(
                Task::Dispose,
                &json!({"as_of": "2026-12-24", "gain": "37500"}),
                &home,
                false
            )
            .unwrap(),
            "Closed on Dec 24, 2026. Total gain: +$37,500.00."
        );
        let lines = previewed(
            Task::Dispose,
            &json!({"as_of": "2026-12-24", "value_before": "462500", "closing_change": "-462500", "gain": "-425000"}),
            "USD",
        );
        assert_eq!(
            lines[0],
            "Left on the asset on Dec 24, 2026: $462,500.00, posted as a change in value of -$462,500.00."
        );
        assert_eq!(lines[1], "Total loss: -$425,000.00");
        let lines = previewed(
            Task::Reconcile,
            &json!({"adjustment": "0", "statement_balance": "10", "as_of": "2026-12-01", "rows_cleared": 3}),
            "USD",
        );
        assert_eq!(lines[1], "3 rows would be marked cleared.");
        assert!(said(Task::Rename, &json!({}), &loan, false).is_none());
    }

    #[test]
    fn switching_holdings_or_the_feeds_sign_asks_first() {
        let detail = json!({"feed_provider": "simplefin"});
        let (action, words, _) = question(
            Task::Holdings,
            Some(&json!({"holdings_source": "manual"})),
            &detail,
        )
        .unwrap();
        assert_eq!(action, "Enter holdings in Purser");
        assert!(
            words.starts_with("Enter this account's holdings in Purser? Its SimpleFIN snapshots")
        );
        let (action, _, _) =
            question(Task::Feed, Some(&json!({"feed_invert": true})), &detail).unwrap();
        assert_eq!(action, "Flip the sign");
        assert!(
            question(
                Task::Investment,
                Some(&json!({"lot_method": "fifo"})),
                &detail
            )
            .is_none()
        );
    }

    #[test]
    fn ordinary_edits_send_only_what_changed() {
        let old = json!({"holdings_source": "feed", "feed_cost_basis": "total", "lot_method": "fifo", "description": null});
        let mut edited = old.clone();
        edited["lot_method"] = json!("hifo");
        edited["description"] = json!("");
        changed_only(&mut edited, &old);
        assert_eq!(edited, json!({"lot_method": "hifo"}));
    }

    #[test]
    fn amounts_and_rates_read_as_the_web_writes_them() {
        assert_eq!(edit_money("1700.0000"), "1700.00");
        assert_eq!(edit_money("12.3450"), "12.345");
        assert_eq!(edit_money("500"), "500");
        assert_eq!(percent("3.2500"), "3.25%");
        assert_eq!(percent("4"), "4%");
        let cats = json!([{"path": "expenses"}, {"path": "expenses.dining"}, {"path": "expenses.dining.coffee"}, {"path": "income.salary"}]);
        assert_eq!(
            leaf_paths(&cats),
            ["expenses.dining.coffee", "income.salary"]
        );
        assert!(needs_adjustment(
            &json!({"type": "checking", "balance": "12.00"})
        ));
        assert!(!needs_adjustment(
            &json!({"type": "loan", "balance": "-12.00"})
        ));
        assert!(!needs_adjustment(
            &json!({"type": "checking", "postings_balance": "0.0000", "balance": "5"})
        ));
    }
}
