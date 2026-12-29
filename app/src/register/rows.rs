//! What one register row shows and offers (the web's `RegisterRow.tsx`, ported): its name and
//! second line, its tags with their meaning, where its category came from, the category cell,
//! the decisions it waits for, and its "More actions" menu. No drawing here: the page draws
//! what [`view`] returns, so the in-process tests check the words and the offers directly.

use super::wire::{ProposedMatch, TransferCandidate, Tx};
use crate::bills::dates::format_date;
use crate::bills::rows::{path_leaf_label, sign};
use crate::money::Amount;
use std::collections::HashMap;

/// Category and account names by ledger path (`GET /categories` and `GET /accounts`).
#[derive(Clone, Debug, Default)]
pub struct Names {
    by_path: HashMap<String, String>,
}

impl Names {
    pub fn new<'a>(named: impl IntoIterator<Item = (&'a str, &'a str)>) -> Self {
        Names {
            by_path: named
                .into_iter()
                .map(|(p, n)| (p.to_string(), n.to_string()))
                .collect(),
        }
    }

    /// A path's name, or its last part in words while the names load.
    pub fn name(&self, path: &str) -> String {
        self.by_path
            .get(path)
            .cloned()
            .unwrap_or_else(|| path_leaf_label(path))
    }

    /// A category cell value in words: a category's name, "Transfer to X" (or "Transfer from
    /// X" on money in), "Securities trade" (the web's `categoryValueLabel`).
    pub fn value_label(&self, value: &str, credit: bool) -> String {
        if value.is_empty() {
            return "—".into();
        }
        if value == SECURITIES_TRADE {
            return "Securities trade".into();
        }
        match value.strip_prefix('[').and_then(|v| v.strip_suffix(']')) {
            Some(path) => transfer_label(&self.name(path), credit),
            None => self.name(value),
        }
    }
}

/// The category picker's value for "Securities trade" (not a path: a colon is never in one).
pub const SECURITIES_TRADE: &str = ":securities_trade";

pub fn transfer_label(account: &str, credit: bool) -> String {
    if credit {
        format!("Transfer from {account}")
    } else {
        format!("Transfer to {account}")
    }
}

/// A quiet tag whose meaning a screen reader hears with it (the web's `ExplainedTag`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tag {
    pub label: String,
    /// The tooltip's title.
    pub name: String,
    pub why: String,
    pub action: Option<String>,
    /// Drawn in the warning colour.
    pub warning: bool,
}

impl Tag {
    fn new(label: &str, why: &str) -> Self {
        let mut name = label.to_string();
        if let Some(first) = name.get_mut(..1) {
            first.make_ascii_uppercase();
        }
        Tag {
            label: label.into(),
            name,
            why: why.into(),
            action: None,
            warning: false,
        }
    }

    fn named(mut self, name: &str) -> Self {
        self.name = name.into();
        self
    }

    fn act(mut self, action: &str) -> Self {
        self.action = Some(action.into());
        self
    }

    fn warn(mut self) -> Self {
        self.warning = true;
        self
    }

    /// "Needs review: no category. A bank-sync row with no category. Give it one …"
    pub fn spoken(&self) -> String {
        match &self.action {
            Some(a) => format!("{}: {} {a}", self.label, self.why),
            None => format!("{}: {}", self.label, self.why),
        }
    }
}

/// What the category cell holds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Cell {
    /// The category picker, with its value (a path, `[account path]` or
    /// [`SECURITIES_TRADE`]).
    Picker { value: String, uncategorized: bool },
    /// A split: its main line "+n", every line (`lines`), and the split card its hover and
    /// keyboard focus show, with the card in words (`said`) for a screen reader; `elsewhere`
    /// when the split belongs to another account's row.
    Split {
        label: String,
        lines: String,
        elsewhere: Option<String>,
        unbacked: bool,
        card: Option<crate::splits::Card>,
        said: String,
    },
    /// Words with their explanation, no picker (a voided row, an opening balance, …).
    Fixed(Tag),
}

/// A decision the row is waiting for, shown as buttons in the category cell.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Decision {
    LinkTransfer,
    NotATransfer,
    Match,
    NotThisOne,
    Accept,
    SendToAi,
}

impl Decision {
    pub fn label(self) -> &'static str {
        match self {
            Decision::LinkTransfer => "Link transfer…",
            Decision::NotATransfer => "Not a transfer",
            Decision::Match => "Match",
            Decision::NotThisOne => "Not this one",
            Decision::Accept => "Accept…",
            Decision::SendToAi => "Send to AI for categorization",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Decision::LinkTransfer => "link",
            Decision::NotATransfer => "not-transfer",
            Decision::Match => "match",
            Decision::NotThisOne => "not-this-one",
            Decision::Accept => "accept",
            Decision::SendToAi => "send-ai",
        }
    }

    pub fn primary(self) -> bool {
        matches!(self, Decision::LinkTransfer | Decision::Match)
    }

    pub fn hint(self) -> Option<&'static str> {
        match self {
            Decision::NotATransfer => Some("These two transactions are never linked automatically"),
            Decision::Accept => Some(
                "The difference is right as it is: accept it, and it no longer needs review. To explain it instead, change its category or split it.",
            ),
            Decision::SendToAi => Some(
                "Send this transaction to the AI model you set up to choose its category. Its payee, description and amount are sent to it.",
            ),
            _ => None,
        }
    }
}

/// An item of the row's "More actions" menu (after the agent's two, which every row has).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Action {
    SetCleared(bool),
    Edit,
    FindTransfer,
    Post,
    Split,
    ConfirmCategory,
    RecategorizeWithAi,
    Void,
    Restore,
    Unlink,
    Unmerge,
    Enter,
    Override,
    MarkPaid,
    /// The bank row that paid an entry, where Mark paid enters it instead (purser#1660).
    FindPayment,
    Skip,
    Delete,
    ReverseValue,
    /// A bank row's transfer pairs over its whole history (`?transaction=`, purser#1491).
    FindTransferPair,
    /// The row's memo on its own (purser#1487), where Edit does not cover it.
    Memo,
    /// The schedule a row belongs to, on Bills & income (the calendar icon's press, purser#1485).
    OpenSchedule,
    /// The row's recommended split, on Needs attention (purser#1486, L62).
    RecommendedSplit,
}

impl Action {
    pub fn label(self, edit_words: &'static str) -> &'static str {
        match self {
            Action::SetCleared(true) => "Mark it cleared",
            Action::SetCleared(false) => "Mark it not cleared",
            Action::Edit => edit_words,
            Action::FindTransfer => "Find transfer",
            Action::Post => "Post",
            Action::Split => "Split…",
            Action::ConfirmCategory => "Confirm category",
            Action::RecategorizeWithAi => "Recategorize with AI",
            Action::Void => "Void…",
            Action::Restore => "Restore",
            Action::Unlink => "Unlink transfer",
            Action::Unmerge => "Undo match",
            Action::Enter => "Enter",
            Action::Override => "Override",
            Action::MarkPaid => "Mark paid",
            Action::FindPayment => "Find payment",
            Action::Skip => "Skip",
            Action::ReverseValue => "Undo asset entry…",
            Action::Delete => "Delete",
            Action::FindTransferPair => "Find transfer…",
            Action::Memo => "Memo…",
            Action::OpenSchedule => "Open schedule",
            Action::RecommendedSplit => "Recommended split…",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Action::Edit => "edit",
            Action::FindTransfer => "find-transfer",
            Action::SetCleared(true) => "mark-cleared",
            Action::SetCleared(false) => "unmark-cleared",
            Action::Post => "post",
            Action::Split => "split",
            Action::ConfirmCategory => "confirm-category",
            Action::RecategorizeWithAi => "recategorize-ai",
            Action::Void => "void",
            Action::Restore => "restore",
            Action::Unlink => "unlink",
            Action::Unmerge => "unmerge",
            Action::Enter => "enter",
            Action::Override => "override",
            Action::MarkPaid => "paid",
            Action::FindPayment => "find-payment",
            Action::Skip => "skip",
            Action::ReverseValue => "reverse-value",
            Action::Delete => "delete",
            Action::FindTransferPair => "find-pairs",
            Action::Memo => "memo",
            Action::OpenSchedule => "open-schedule",
            Action::RecommendedSplit => "recommended-split",
        }
    }

    pub fn destructive(self) -> bool {
        matches!(self, Action::Skip | Action::Delete | Action::ReverseValue)
    }

    /// The question asked before it runs (the web's `window.confirm`).
    pub fn confirm(self) -> Option<&'static str> {
        match self {
            Action::Unmerge => Some(
                "Undo match? The bank transaction gets its category back and the covered split entries will wait for bank transactions again.",
            ),
            Action::Unlink => {
                Some("Unlink this transfer? The original bank transactions come back.")
            }
            Action::Skip => Some("Skip this occurrence? It will not come back."),
            Action::ReverseValue => Some(
                "Undo this entry? Purser records a reversal and keeps the original in history.",
            ),
            Action::Delete => {
                Some("Delete this transaction? Purser keeps it in the history as void.")
            }
            _ => None,
        }
    }

    pub fn hint(self) -> Option<&'static str> {
        match self {
            Action::ConfirmCategory => {
                Some("Keep this category when the bank posts the transaction.")
            }
            Action::RecategorizeWithAi => Some(
                "Send this transaction to the AI model you set up to choose its category again. Its payee, description and amount are sent to it.",
            ),
            _ => None,
        }
    }
}

/// What the page knows beyond the row itself.
#[derive(Clone, Copy, Debug, Default)]
pub struct Context<'a> {
    /// The register's account path.
    pub account_path: &'a str,
    pub currency: &'a str,
    pub names: Option<&'a Names>,
    /// Transfer pairs a save just answered (decision 242), shown until the row's own card
    /// (`Tx::transfer_card`) exists.
    pub candidates: &'a [TransferCandidate],
    pub proposed: &'a [ProposedMatch],
    /// An AI provider is configured for categorization.
    pub ai_configured: bool,
    /// A brokerage account whose holdings come from the feed ("Securities trade").
    pub brokerage_feed: bool,
    /// Nothing on the account waits for a bank row (no feed, or a loan or property): no words
    /// about one.
    pub no_feed: bool,
    /// The account is a loan or property with a feed (`AccountDetail::stays_pending`): an entry
    /// there is never posted by hand, so the lender's own row can still match it (purser#1660).
    pub stays_pending: bool,
}

/// A row as the register shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RowView {
    pub name: String,
    pub second_line: Option<String>,
    /// The calendar icon before the payee: the schedule the row belongs to (purser#1485).
    pub schedule: Option<ScheduleMark>,
    pub tags: Vec<Tag>,
    pub cell: Cell,
    /// Recommended split, transfer and match, in the web's order (purser#1486).
    pub recommended: Vec<Recommendation>,
    pub decisions: Vec<Decision>,
    /// "Split loan payment": the remainder's amount and category.
    pub remainder: Option<(String, String)>,
    pub amount: String,
    /// "was $12.00" under a voided row's zero.
    pub was: Option<String>,
    pub balance: Option<String>,
    /// The clearing mark's words (cleared, pending, not cleared, with the day).
    pub clearing: Option<(String, String)>,
    pub actions: Vec<Action>,
    /// The menu's Edit words: "Edit" or "Edit transaction…".
    pub edit_words: &'static str,
    pub dimmed: bool,
    pub credit: bool,
}

/// The calendar icon before a scheduled row's payee (purser#1485, server decision 411): an
/// occurrence of a schedule, or the bank row that paid one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScheduleMark {
    pub id: String,
    /// "Scheduled: Rent": the icon's name.
    pub name: String,
    /// "Paid Rent (monthly)" or "Expected from Rent (monthly)": the tooltip's first line.
    pub title: String,
    /// What it means, or that the person edited the occurrence.
    pub body: &'static str,
}

impl ScheduleMark {
    /// The tooltip's last line: what pressing the icon does.
    pub const ACTION: &'static str = "Click to open the schedule.";

    /// The icon in the row's spoken name: "Paid Rent (monthly)", and a pinned occurrence's
    /// words.
    pub fn spoken(&self) -> String {
        if self.body == PINNED {
            format!("{}. {}", self.title, self.body)
        } else {
            self.title.clone()
        }
    }
}

const PINNED: &str = "You edited this occurrence: the schedule's changes leave it alone.";

/// The schedule icon of a row with `brief` (the register's and the Overview's): a bank row that
/// settled an occurrence (no `schedule_id`), or an occurrence posted as paid, "Paid"; an
/// occurrence still to come, "Expected from" (the web's `ScheduleIcon`).
pub fn schedule_mark(
    brief: &super::wire::ScheduleBrief,
    schedule_id: Option<&str>,
    status: &str,
    pinned: bool,
) -> ScheduleMark {
    let paid = schedule_id.is_none() || status == "posted";
    ScheduleMark {
        id: brief.id.clone(),
        name: format!("Scheduled: {}", brief.name),
        title: format!(
            "{} {} ({})",
            if paid { "Paid" } else { "Expected from" },
            brief.name,
            brief.cadence
        ),
        body: if pinned {
            PINNED
        } else if paid {
            "This row paid one of the schedule's occurrences."
        } else {
            "One of the schedule's occurrences."
        },
    }
}

/// A recommendation's kind (purser#1486, server decision 412).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecKind {
    Split,
    Transfer,
    Match,
}

impl RecKind {
    pub fn label(self) -> &'static str {
        match self {
            RecKind::Split => "Recommended split",
            RecKind::Transfer => "Recommended transfer",
            RecKind::Match => "Recommended match",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            RecKind::Split => "split",
            RecKind::Transfer => "transfer",
            RecKind::Match => "match",
        }
    }
}

/// What accepting a recommendation does, as its preview card shows it: a title, what it is,
/// labelled facts and a split's lines grouped as the split card groups them; for a match, the
/// row as it will be recorded, where the server says (`recorded`). It ends with its figures: the
/// buttons beside it say what they do (L118).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Preview {
    pub title: &'static str,
    pub sub: Option<String>,
    pub facts: Vec<(&'static str, String)>,
    pub lines: Option<crate::splits::Card>,
    pub recorded: Option<super::recorded::Recorded>,
}

/// One recommendation on a row: its chip's label and preview, and the preview in words (the
/// preview is visual; the chip and the row's spoken name carry the words).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Recommendation {
    pub kind: RecKind,
    pub preview: Preview,
    pub words: String,
}

/// "Copied from your Dec 1, 2026 split of Acme Corp Payroll ($2,400.00)", or "Copied from
/// the schedule Acme Corp Payroll" (the web's `copiedFrom`).
fn copied_from(
    schedule: Option<&str>,
    date: Option<&str>,
    payee: Option<&str>,
    amount: Option<&str>,
    currency: &str,
) -> String {
    if let Some(s) = schedule.filter(|s| !s.is_empty()) {
        return format!("Copied from the schedule {s}");
    }
    let mut parts = vec!["Copied from your".to_string()];
    if let Some(d) = date {
        parts.push(format_date(Some(d)));
    }
    parts.push("split".into());
    if let Some(p) = payee.filter(|p| !p.is_empty()) {
        parts.push(format!("of {p}"));
    }
    let text = parts.join(" ");
    match amount {
        Some(a) => format!("{text} ({})", money(Some(a), currency)),
        None => text,
    }
}

/// A recommended split's lines as the split card shows a split, headed "Recommended split",
/// and the same in words ("Lines: Salary plus $2,000.00, …. total plus $2,410.33. Copied …").
fn recommended_lines(
    lines: &[super::wire::TargetLine],
    account_path: &str,
    sub: String,
    names: &Names,
    currency: &str,
) -> Option<(crate::splits::Card, String)> {
    let brief: Vec<crate::splits::Line> = lines
        .iter()
        .map(|l| crate::splits::Line {
            target: &l.target,
            amount: &l.amount,
            unbacked: false,
            change: None,
        })
        .collect();
    let name = |p: &str| names.name(p);
    let mut card = crate::splits::card(&brief, &names.name(account_path), None, &name)?;
    card.title = RecKind::Split.label().into();
    card.sub = Some(sub.clone());
    let named = brief
        .iter()
        .map(|l| {
            format!(
                "{} {}",
                crate::splits::line_name(l, &name),
                crate::splits::spoken_signed(l.amount, currency)
            )
        })
        .collect::<Vec<_>>()
        .join(", ");
    let words = format!(
        "Lines: {named}. total {}. {sub}",
        crate::splits::spoken_signed(&card.total, currency)
    );
    Some((card, words))
}

/// A match's preview from a server that does not say what the row is recorded as (before
/// purser#1573): the schedule's own category or lines, and the difference.
fn match_without_recorded(
    m: &ProposedMatch,
    own_path: &str,
    credit: bool,
    names: &Names,
    currency: &str,
) -> Recommendation {
    let name = m
        .schedule_name
        .as_deref()
        .or(m.expected_payee.as_deref())
        .or(m.expected_description.as_deref())
        .unwrap_or("an expected row");
    let subject = if m.schedule_name.is_some() {
        format!("Pays the scheduled {name}")
    } else {
        format!("Matches {name}")
    };
    let mut facts = Vec::new();
    let mut words = vec![subject.clone()];
    if let Some(d) = m.expected_date.as_deref() {
        facts.push(("Expected", format_date(Some(d))));
        words.push(format!("expected {}", format_date(Some(d))));
    }
    if let Some(a) = m.expected_amount.as_deref() {
        facts.push(("Amount", crate::splits::signed(a, currency)));
        words.push(crate::splits::spoken_signed(a, currency));
    }
    if let Some(c) = m.expected_category.as_deref() {
        let label = names.value_label(c, credit);
        facts.push(("Category", label.clone()));
        words.push(format!("category {label}"));
    }
    let lines = if m.expected_lines.is_empty() {
        None
    } else {
        let sub = copied_from(m.schedule_name.as_deref(), None, None, None, currency);
        recommended_lines(&m.expected_lines, own_path, sub, names, currency).map(|(card, said)| {
            words.push(said);
            card
        })
    };
    if let Some(v) = m.variance.as_deref().filter(|v| sign(v) != 0) {
        facts.push(("Difference", crate::splits::signed(v, currency)));
        words.push(format!(
            "difference {}",
            crate::splits::spoken_signed(v, currency)
        ));
    }
    Recommendation {
        kind: RecKind::Match,
        preview: Preview {
            title: RecKind::Match.label(),
            sub: Some(subject),
            facts,
            lines,
            recorded: None,
        },
        words: words.join(", "),
    }
}

/// A decimal string's opposite ("12.00" → "-12.00").
fn negated(v: &str) -> String {
    match v.strip_prefix('-') {
        Some(rest) => rest.to_string(),
        None => format!("-{}", v.trim_start_matches('+')),
    }
}

fn money(v: Option<&str>, currency: &str) -> String {
    v.and_then(Amount::parse)
        .map(|a| a.display_in(currency))
        .unwrap_or_else(|| "—".into())
}

/// An amount with its sign shown on money in ("+$12.00"), as the web's register.
pub fn signed(v: Option<&str>, currency: &str) -> String {
    let shown = money(v, currency);
    if v.is_some_and(|a| sign(a) > 0) {
        format!("+{shown}")
    } else {
        shown
    }
}

/// Every row that is not cleared can be marked, a manual transaction still waiting for its bank
/// row included; one the bank lists as pending clears when the bank posts it. Only a person's or
/// agent's mark can be undone.
pub fn clearing_action(t: &Tx) -> Option<Action> {
    if t.voided() {
        return None;
    }
    match t.clearing_status.as_deref()? {
        "cleared" if t.clearing_marked => Some(Action::SetCleared(false)),
        "not_cleared" => Some(Action::SetCleared(true)),
        _ => None,
    }
}

/// The clearing mark's words. `waits`: a manual transaction or a transfer still waits for its bank
/// transaction, which marking it cleared does not end. On an account without a bank feed
/// (`no_feed`) nothing waits, and the words name neither the bank nor the online sync.
fn clearing_words(
    status: &str,
    date: &str,
    marked: bool,
    waits: bool,
    no_feed: bool,
) -> Option<String> {
    let day = format_date(Some(date));
    let day = day.split(',').next().unwrap_or(&day).to_string();
    Some(match status {
        "cleared" if marked && waits && !no_feed => {
            format!("Cleared: marked cleared on {day}, the online sync has not seen it yet")
        }
        "cleared" if marked => format!("Cleared: marked cleared on {day}"),
        // Posted by a feed the account no longer has.
        "cleared" if no_feed => format!("Cleared: posted on {day}"),
        "cleared" => format!("Cleared: the bank posted it on {day}"),
        "pending" => format!("Pending at the bank since {day}: seen, not posted yet"),
        "not_cleared" if no_feed => format!("Not cleared: in Purser since {day}"),
        "not_cleared" => {
            format!("Not cleared: in Purser since {day}, the online sync has not seen it yet")
        }
        _ => return None,
    })
}

/// A split row's lines as `splits` takes them.
fn split_lines(t: &Tx) -> Vec<crate::splits::Line<'_>> {
    t.split_brief
        .iter()
        .map(|l| crate::splits::Line {
            target: &l.target,
            amount: &l.amount,
            unbacked: l.unbacked,
            change: None,
        })
        .collect()
}

/// The main line of a split and the rest, as the web names a split row.
fn split_summary(t: &Tx, names: &Names, currency: &str) -> (String, String) {
    crate::splits::summary(
        &split_lines(t),
        t.split_lines,
        t.amount.as_deref(),
        &|p: &str| names.name(p),
        currency,
    )
}

/// The split card (decision 210) the row's split cell shows on hover and keyboard focus: seen
/// from another account's register, the web's "One line of a split on <account>" with this
/// account's line marked.
fn split_card(t: &Tx, names: &Names, account_path: &str) -> Option<crate::splits::Card> {
    let own = t.split_account_path.as_deref().unwrap_or(account_path);
    let elsewhere = own != account_path;
    let card = crate::splits::card(
        &split_lines(t),
        &names.name(own),
        elsewhere.then_some(account_path),
        &|p: &str| names.name(p),
    )?;
    Some(if elsewhere {
        let payee = t
            .payee
            .clone()
            .filter(|p| !p.is_empty())
            .or_else(|| t.description.clone())
            .unwrap_or_default();
        card.seen_from_elsewhere(&names.name(own), &[payee, format_date(Some(&t.date))])
            .with_hint("Click to open the split")
    } else {
        card.with_hint("Click to edit the lines")
    })
}

/// A transfer pair seen from row `id`: "A transfer to ⟨account⟩", its facts (the other row's
/// date, bank text and amount) and the same in words (the web's `transferWords`).
fn pair_preview(
    id: &str,
    c: &TransferCandidate,
    currency: &str,
) -> (String, Vec<(&'static str, String)>, String) {
    let outgoing = c.outgoing_id == id;
    let (text, account, date) = if outgoing {
        (
            &c.incoming_description,
            &c.incoming_account_name,
            &c.incoming_date,
        )
    } else {
        (
            &c.outgoing_description,
            &c.outgoing_account_name,
            &c.outgoing_date,
        )
    };
    // The other row's own amount: money arriving there when this row is the money out.
    let amount = if outgoing {
        c.amount.clone()
    } else {
        negated(&c.amount)
    };
    let subject = format!(
        "A transfer {} {}",
        if outgoing { "to" } else { "from" },
        account.as_deref().unwrap_or("another account")
    );
    let mut facts = Vec::new();
    let mut words = vec![subject.clone()];
    if let Some(d) = date {
        facts.push(("Its date", format_date(Some(d))));
        words.push(format!("its date {}", format_date(Some(d))));
    }
    if let Some(text) = text.as_deref().filter(|t| !t.is_empty()) {
        facts.push(("Bank text", text.to_string()));
        words.push(format!("bank text {text}"));
    }
    facts.push(("Its amount", crate::splits::signed(&amount, currency)));
    words.push(crate::splits::spoken_signed(&amount, currency));
    (subject, facts, words.join(", "))
}

/// A pair Find transfer… found, in words, seen from row `id`.
pub fn pair_words(id: &str, c: &TransferCandidate, currency: &str) -> String {
    pair_preview(id, c, currency).2
}

/// The row's recommended transfer pair: its open card (purser#1491), else one a save just
/// answered (decision 242).
pub fn row_candidate<'a>(
    t: &'a Tx,
    saved: &'a [TransferCandidate],
) -> Option<&'a TransferCandidate> {
    t.transfer_card.as_ref().or_else(|| {
        saved
            .iter()
            .find(|c| c.outgoing_id == t.id || c.incoming_id == t.id)
    })
}

/// Rows that can take a split (the web's `canSplit`).
pub fn can_split(t: &Tx) -> bool {
    t.split_lines == 0
        && t.merge.is_none()
        && !t.is_transfer
        && !t.securities_trade
        && !t.value_change
        && !t.starting_balance
        && sign(t.amount.as_deref().unwrap_or("0")) != 0
        && t.void.is_none()
        && (t.status == "posted" || t.status == "pending")
}

/// Rows that can be voided (the web's `canVoid`).
pub fn can_void(t: &Tx) -> bool {
    (t.status == "posted" || t.status == "pending")
        && (t.waiting_for_bank != Some(true)
            || t.schedule_id.is_some()
            || (t.is_transfer && t.transfer_editable))
        && t.void.is_none()
        && (!t.is_transfer || t.transfer_editable)
        && t.split_lines == 0
        && t.merge.is_none()
        && !t.securities_trade
        && !t.value_change
        && !t.starting_balance
        && !t.balance_adjustment
}

/// The category picker's value for a row.
pub fn category_value(t: &Tx) -> String {
    if t.is_transfer {
        format!("[{}]", t.transfer_account_path.as_deref().unwrap_or(""))
    } else if t.securities_trade {
        SECURITIES_TRADE.into()
    } else {
        t.category_path.clone().unwrap_or_default()
    }
}

fn is_uncategorized(value: &str) -> bool {
    value.is_empty() || value == "uncategorized" || value.ends_with(".uncategorized")
}

fn review_tag(reason: Option<&str>) -> Tag {
    let (label, what, action) = match reason {
        Some("uncategorized") => (
            "no category",
            "A bank transaction with no category.",
            "Give it one and it no longer needs review.",
        ),
        Some("reconciliation_adjustment") => (
            "reconciliation adjustment",
            "The difference a reconcile posted.",
            "Change its category or split it to explain it, or accept it as it is.",
        ),
        _ => {
            return Tag::new("Needs review", "This row needs review.").warn();
        }
    };
    Tag {
        label: "Needs review".into(),
        name: format!("Needs review: {label}"),
        why: format!("{label}. {what}"),
        action: Some(action.into()),
        warning: true,
    }
}

fn split_entry_tag(state: &str) -> Option<Tag> {
    let (label, why) = match state {
        "waiting" => (
            "waiting for its bank transaction",
            "This split's line counts on this account now. When this account's own bank transaction arrives, Purser matches it to the entry when certain, or you match the two.",
        ),
        "kept" => (
            "kept",
            "Kept as it is: the bank feed will not send a transaction for it. Undo Keep in the split editor takes it back.",
        ),
        "covered_by_starting_balance" => (
            "covered by the starting balance",
            "Dated before the account's starting balance, which already counts it: no bank transaction will match it.",
        ),
        "before_feed" => (
            "before the bank feed",
            "Dated before this account's bank feed began: no bank transaction will come for it, and the balance true-up corrects the account.",
        ),
        "no_feed" => (
            "no bank feed",
            "This account has no bank feed, so the entry is its record here.",
        ),
        _ => return None,
    };
    Some(Tag::new(label, why))
}

/// Everything the register shows and offers for one row.
pub fn view(t: &Tx, cx: &Context) -> RowView {
    let empty = Names::default();
    let names = cx.names.unwrap_or(&empty);
    let currency = cx.currency;
    let credit = t.credit();
    let voided = t.voided();
    let hand = t.hand_entry();
    let waiting = t.waiting_for_bank == Some(true);
    let instance = t.status == "expected" && t.schedule_id.is_some();
    let entered_flat =
        t.status == "pending" && t.schedule_id.is_some() && !t.is_transfer && t.split_lines == 0;
    let unscheduled = t.schedule_id.is_none() && (t.status == "expected" || (hand && waiting));
    let value = category_value(t);
    let uncategorized = is_uncategorized(&value);

    // The name: a transfer reads by its other account, from this account's side.
    let transfer_name = (t.is_transfer && t.split_lines == 0 && t.merge.is_none())
        .then_some(t.transfer_account_path.as_deref())
        .flatten()
        .map(|p| transfer_label(&names.name(p), credit));
    let name = transfer_name.clone().unwrap_or_else(|| {
        t.payee
            .clone()
            .filter(|p| !p.is_empty())
            .or_else(|| t.description.clone().filter(|d| !d.is_empty()))
            .unwrap_or_else(|| "—".into())
    });
    let second_line = match &transfer_name {
        Some(label) => {
            let mut said = vec![label.trim().to_lowercase()];
            let mut parts = Vec::new();
            for raw in [&t.payee, &t.memo] {
                let Some(text) = raw.as_deref().map(str::trim).filter(|s| !s.is_empty()) else {
                    continue;
                };
                let lower = text.to_lowercase();
                if said.contains(&lower) {
                    continue;
                }
                said.push(lower);
                parts.push(text.to_string());
            }
            (!parts.is_empty()).then(|| parts.join(" · "))
        }
        // The person's memo, never the bank's text (purser#1487, L64).
        None => t.memo.clone().filter(|m| !m.trim().is_empty()),
    };

    // Tags under the name.
    let mut tags = Vec::new();
    if t.status == "void" && !voided {
        tags.push(Tag::new("Void", "This row is void."));
    }
    if voided {
        tags.push(
            Tag::new("VOID", "It counts zero, and no sync brings it back.")
                .named("Voided")
                .act("Restore undoes it."),
        );
    }
    if instance {
        tags.push(Tag::new(
            "Expected",
            "Expected from a scheduled transaction; not in the balance yet",
        ));
    } else if t.status == "expected" && !hand {
        tags.push(Tag::new(
            "Expected",
            if cx.no_feed {
                "Not in the balance yet"
            } else {
                "Not in the balance until the bank's transaction matches it"
            },
        ));
    }
    // Who made a row, how its category was chosen and who linked a transfer are in its
    // History, not tags (purser#1484); a pinned occurrence says so in its schedule icon's
    // tooltip (purser#1485).
    if t.needs_review {
        tags.push(review_tag(t.review_reason.as_deref()));
    }
    if let Some(tag) = t.split_entry.as_deref().and_then(split_entry_tag) {
        tags.push(tag);
    }

    // The category cell.
    let cell = if voided {
        let note = t.void.as_ref().and_then(|v| v.note.as_deref());
        Cell::Fixed(match note.filter(|n| !n.trim().is_empty()) {
            Some(note) => Tag::new("Voided", note).named("Note"),
            None => Tag::new("Voided", "It counts zero, and no sync brings it back."),
        })
    } else if let Some(record) = &t.merge {
        let mut description = if record["automatic"] == true {
            "Purser matched this bank transaction automatically.".to_string()
        } else {
            "This bank transaction matches the split entries it covers.".to_string()
        };
        for c in record["covers"].as_array().into_iter().flatten() {
            let name = c["payee"]
                .as_str()
                .filter(|s| !s.is_empty())
                .or_else(|| c["memo"].as_str())
                .unwrap_or("Split");
            description.push_str(&format!(
                " {} · {} · {}.",
                name,
                format_date(c["date"].as_str()),
                money(c["amount"].as_str(), cx.currency)
            ));
        }
        Cell::Fixed(Tag::new("Matched", &description).named("Matched"))
    } else if t.value_change {
        Cell::Fixed(if t.money_put_in {
            Tag::new(
                "Money put in",
                "Money put into this asset that no tracked account paid.",
            )
            .act("To correct it, undo it and record the right figure.")
        } else {
            Tag::new("Value change", "A change in this asset's value.")
                .act("To correct it, choose Undo asset entry and record the right figure.")
        })
    } else if t.opening_balance {
        Cell::Fixed(
            Tag::new(
                "Opening balance",
                "What the account held when the imported file began, as the file states it. It is neither spending nor income.",
            )
            .act("To correct the account's balance, reconcile it to a statement."),
        )
    } else if t.starting_balance {
        Cell::Fixed(
            Tag::new(
                "Starting balance",
                "What the account held before its first transaction, taken from the balance the bank reported. It is neither spending nor income. Purser lowers it by itself when older history is imported.",
            )
            .act("To correct the account's balance, reconcile it to a statement."),
        )
    } else if t.balance_adjustment {
        Cell::Fixed(
            Tag::new(
                "Balance adjustment (invested cash)",
                "Purser posted this after a sync so the account's cash plus its holdings equal the balance the broker reported (for example a buy the broker never sent as a transaction). It is neither spending nor income.",
            )
            .named("Balance adjustment")
            .act("Turn the balance true-up off in the account's settings to stop future ones."),
        )
    } else if t.securities_trade && t.securities_trade_locked {
        Cell::Fixed(
            Tag::new(
                "Securities trade",
                "The cash of a securities trade. It moves with the trade.",
            )
            .act(
                "To correct it, reverse the trade's position event (an agent's reverse_position_event, or the REST API) instead of editing this row.",
            ),
        )
    } else if t.split_lines > 0 {
        let (label, lines) = split_summary(t, names, currency);
        let card = split_card(t, names, cx.account_path);
        let said = card
            .as_ref()
            .map(|c| c.spoken(currency))
            .unwrap_or_default();
        let elsewhere = t
            .split_account_path
            .as_deref()
            .filter(|p| *p != cx.account_path)
            .map(|p| names.name(p));
        Cell::Split {
            label: match &elsewhere {
                Some(acct) => format!("Split from {acct}"),
                None => label,
            },
            lines,
            elsewhere,
            unbacked: t.split_unbacked && t.split_entry.is_none(),
            card,
            said,
        }
    } else {
        Cell::Picker {
            value: value.clone(),
            uncategorized,
        }
    };

    // Recommendations and decisions in the category cell (purser#1486).
    let own_path = t.account_path.as_deref().unwrap_or(cx.account_path);
    let mut recommended = Vec::new();
    let mut decisions = Vec::new();
    if let Some(card) = &t.split_card {
        let sub = copied_from(
            card.schedule.as_deref(),
            card.copied_from_date.as_deref(),
            card.payee.as_deref(),
            card.copied_from_amount.as_deref(),
            currency,
        );
        if let Some((lines, words)) = recommended_lines(&card.lines, own_path, sub, names, currency)
        {
            recommended.push(Recommendation {
                kind: RecKind::Split,
                preview: Preview {
                    title: RecKind::Split.label(),
                    sub: None,
                    facts: Vec::new(),
                    lines: Some(lines),
                    recorded: None,
                },
                words,
            });
        }
    }
    // The row's open card (purser#1491), else a pair its save just answered (decision 242).
    let candidate = row_candidate(t, cx.candidates);
    if let Some(c) = candidate {
        let (subject, facts, words) = pair_preview(&t.id, c, currency);
        recommended.push(Recommendation {
            kind: RecKind::Transfer,
            preview: Preview {
                title: RecKind::Transfer.label(),
                sub: Some(subject),
                facts,
                lines: None,
                recorded: None,
            },
            words,
        });
        decisions.extend([Decision::LinkTransfer, Decision::NotATransfer]);
    }
    if let Some(m) = cx.proposed.iter().find(|m| m.posted_id == t.id) {
        let amount = t.amount.as_deref().unwrap_or("0");
        let recorded = super::recorded::Recorded::of(m, amount, &|p| names.name(p), currency);
        recommended.push(match recorded {
            Some(recorded) => Recommendation {
                kind: RecKind::Match,
                words: recorded.words.clone(),
                preview: Preview {
                    title: RecKind::Match.label(),
                    sub: Some(recorded.subject.clone()),
                    facts: Vec::new(),
                    lines: None,
                    recorded: Some(recorded),
                },
            },
            None => match_without_recorded(m, own_path, credit, names, currency),
        });
        decisions.extend([Decision::Match, Decision::NotThisOne]);
    }
    let ordinary = t.split_lines == 0
        && t.merge.is_none()
        && !t.is_transfer
        && !t.securities_trade
        && !t.value_change
        && !t.starting_balance
        && !t.balance_adjustment;
    let can_ask_ai =
        cx.ai_configured && ordinary && !waiting && (t.status == "pending" || t.status == "posted");
    // A one-sided bank row with no recommended transfer finds its pairs from the menu, over its
    // whole history (purser#1491, server decision 417).
    let find_pairs = ordinary
        && t.origin == "import"
        && !voided
        && t.void.is_none()
        && (t.status == "posted" || t.status == "pending")
        && candidate.is_none();
    if t.review_reason.as_deref() == Some("reconciliation_adjustment") {
        decisions.push(Decision::Accept);
    }
    if can_ask_ai && uncategorized {
        decisions.push(Decision::SendToAi);
    }

    // The "More actions" menu.
    let mut actions = Vec::new();
    let mut edit_words = "Edit";
    let editable_transfer =
        t.transfer_editable && (t.status == "expected" || t.status == "pending");
    if editable_transfer && t.status == "pending" && !voided {
        actions.push(Action::FindTransfer);
    }
    if editable_transfer && !voided {
        actions.push(Action::Edit);
        edit_words = "Edit transaction…";
    }
    // A pending manual transaction is edited in place whether or not a bank row will come for
    // it; one that waits lists Edit beside Mark paid below.
    if (entered_flat || (hand && !unscheduled)) && !voided && !actions.contains(&Action::Edit) {
        actions.push(Action::Edit);
    }
    // On a loan or property with a feed Mark paid enters a planned bill, and the lender's row,
    // where there is one, is found by its own item.
    let enters_paid = cx.stays_pending && !t.is_transfer;
    let find_row = if enters_paid {
        Action::FindPayment
    } else {
        Action::MarkPaid
    };
    if t.status == "pending"
        && !waiting
        && !enters_paid
        && (t.origin == "human" || t.origin == "agent")
    {
        actions.push(Action::Post);
    }
    if can_split(t) {
        actions.push(Action::Split);
    }
    let confirm_category = ordinary
        && !uncategorized
        && t.status == "pending"
        && t.origin == "import"
        && matches!(
            t.category_source.as_deref(),
            Some("ai" | "rule" | "deterministic")
        );
    if confirm_category {
        actions.push(Action::ConfirmCategory);
    }
    if can_ask_ai && !uncategorized {
        actions.push(Action::RecategorizeWithAi);
    }
    if can_void(t) {
        actions.push(Action::Void);
    }
    if voided {
        actions.push(Action::Restore);
    }
    if t.merge.as_ref().is_some_and(|r| r["merge_id"].is_string()) {
        actions.push(Action::Unmerge);
    }
    if t.has_linked_originals {
        actions.push(Action::Unlink);
    }
    if instance {
        actions.extend([
            Action::Enter,
            Action::Override,
            Action::MarkPaid,
            Action::Skip,
        ]);
        if enters_paid {
            actions.insert(actions.len() - 1, Action::FindPayment);
        }
    }
    if ((entered_flat && waiting)
        || (enters_paid && t.status == "pending" && (entered_flat || hand)))
        && !actions.contains(&find_row)
    {
        actions.push(find_row);
    }
    if unscheduled {
        if hand && !editable_transfer && !actions.contains(&Action::Edit) {
            actions.push(Action::Edit);
        }
        if !actions.contains(&find_row) {
            actions.push(find_row);
        }
        actions.push(Action::Delete);
    }

    if t.value_change
        && t.status == "posted"
        && !t.has_linked_originals
        && !voided
        && t.amount
            .as_deref()
            .and_then(crate::money::Amount::parse)
            .is_some_and(|a| a.is_positive() || a.is_negative())
    {
        actions.push(Action::ReverseValue);
    }
    if find_pairs {
        actions.push(Action::FindTransferPair);
    }
    // Every posted or pending row takes a memo (purser#1487); a row Edit opens has it there.
    if !actions.contains(&Action::Edit)
        && !voided
        && t.void.is_none()
        && t.merge.is_none()
        && (t.status == "posted" || t.status == "pending")
    {
        actions.push(Action::Memo);
    }
    if super::correction::editable(t) && !actions.contains(&Action::Edit) {
        actions.push(Action::Edit);
        edit_words = "Edit transaction…";
    }
    if t.schedule.is_some() {
        actions.push(Action::OpenSchedule);
    }
    if t.split_card.is_some() {
        actions.push(Action::RecommendedSplit);
    }

    let remainder = (t.is_transfer && t.remainder_amount.is_some())
        .then(|| {
            t.category_path.as_ref().map(|c| {
                (
                    money(t.remainder_amount.as_deref(), currency),
                    names.name(c),
                )
            })
        })
        .flatten();

    let schedule = t
        .schedule
        .as_ref()
        .map(|s| schedule_mark(s, t.schedule_id.as_deref(), &t.status, t.schedule_pinned));

    RowView {
        name,
        second_line,
        schedule,
        tags,
        cell,
        recommended,
        decisions,
        remainder,
        amount: signed(t.amount.as_deref(), currency),
        was: voided
            .then(|| t.void.as_ref().and_then(|v| v.amount.as_deref()))
            .flatten()
            .map(|a| format!("was {}", money(Some(a), currency))),
        balance: t.balance.as_deref().map(|b| money(Some(b), currency)),
        clearing: t
            .clearing_status
            .as_deref()
            .zip(t.clearing_date.as_deref())
            .and_then(|(s, d)| {
                clearing_words(s, d, t.clearing_marked, t.unmatched.is_some(), cx.no_feed)
                    .map(|w| (s.to_string(), w))
            }),
        actions,
        edit_words,
        dimmed: t.status == "void" || voided,
        credit,
    }
}

impl RowView {
    /// The row's recommendation of `kind`, if it has one.
    pub fn recommendation(&self, kind: RecKind) -> Option<&Recommendation> {
        self.recommended.iter().find(|r| r.kind == kind)
    }

    /// The category cell in words.
    pub fn category_words(&self, names: &Names) -> String {
        match &self.cell {
            Cell::Picker {
                uncategorized: true,
                ..
            } => "Uncategorized".into(),
            Cell::Picker { value, .. } => names.value_label(value, self.credit),
            Cell::Split { label, said, .. } => {
                if said.is_empty() {
                    label.clone()
                } else {
                    format!("{label}. {said}")
                }
            }
            Cell::Fixed(tag) => tag.label.clone(),
        }
    }

    /// The row's accessible name: payee, amount, date and cleared state first (the §10 gate's
    /// order), then the category, the balance and the tags.
    pub fn spoken(&self, core: &crate::data::Row, names: &Names) -> String {
        let mut parts = vec![core.accessible_label()];
        if let Some(s) = &self.schedule {
            parts.push(s.spoken());
        }
        parts.push(self.category_words(names));
        for r in &self.recommended {
            parts.push(format!("{}: {}", r.kind.label(), r.words));
        }
        if let Some(b) = &self.balance {
            parts.push(format!("balance {}", crate::money::spoken(b.clone())));
        }
        for tag in &self.tags {
            parts.push(tag.spoken());
        }
        parts.join(", ")
    }
}

#[cfg(test)]
mod clearing_tests {
    use super::*;

    #[test]
    fn a_pending_manual_transaction_is_edited_whether_or_not_it_waits() {
        let mut t = Tx {
            status: "pending".into(),
            origin: "human".into(),
            amount: Some("-55.00".into()),
            ..Tx::default()
        };
        let actions = |t: &Tx| view(t, &Context::default()).actions;
        // No feed: nothing to wait for (purser#1660).
        for waits in [Some(false), None, Some(true)] {
            t.waiting_for_bank = waits;
            for lines in [0, 2] {
                t.split_lines = lines;
                let offered = actions(&t);
                assert!(offered.contains(&Action::Edit), "{waits:?} {lines}");
                assert!(!offered.contains(&Action::Memo), "Edit has the memo");
            }
        }
        // A bank's own pending row is the bank's.
        t.origin = "import".into();
        t.waiting_for_bank = None;
        assert!(!actions(&t).contains(&Action::Edit));
    }

    #[test]
    fn an_entry_on_a_loan_with_a_feed_is_never_posted_and_finds_its_payment() {
        let cx = Context {
            no_feed: true,
            stays_pending: true,
            ..Context::default()
        };
        let mut t = Tx {
            status: "pending".into(),
            origin: "human".into(),
            amount: Some("55.00".into()),
            ..Tx::default()
        };
        for (origin, schedule, lines) in [
            ("human", None, 0),
            ("agent", None, 2),
            ("rule", Some("s-1"), 0),
        ] {
            t.origin = origin.into();
            t.schedule_id = schedule.map(String::from);
            t.split_lines = lines;
            let offered = view(&t, &cx).actions;
            assert!(offered.contains(&Action::FindPayment), "{origin}");
            assert!(!offered.contains(&Action::Post), "{origin}");
            assert!(!offered.contains(&Action::MarkPaid), "{origin}");
        }
        // A planned bill is marked paid, which enters it, or matched to the lender's row.
        t.status = "expected".into();
        t.origin = "rule".into();
        t.split_lines = 0;
        let planned = view(&t, &cx).actions;
        for action in [Action::MarkPaid, Action::FindPayment] {
            assert!(planned.contains(&action), "{action:?}");
        }
        // Without a feed nothing changes.
        let by_hand = Context {
            stays_pending: false,
            ..cx
        };
        assert!(
            !view(&t, &by_hand).actions.contains(&Action::FindPayment)
                && view(&t, &by_hand).actions.contains(&Action::MarkPaid)
        );
    }

    #[test]
    fn every_row_not_cleared_and_every_personal_mark_is_a_button() {
        let mut t = Tx {
            status: "posted".into(),
            clearing_date: Some("2026-12-12".into()),
            clearing_status: Some("not_cleared".into()),
            ..Tx::default()
        };
        assert_eq!(clearing_action(&t), Some(Action::SetCleared(true)));
        // A manual transaction waiting for its bank row too.
        t.unmatched = Some("hand_entry".into());
        t.waiting_for_bank = Some(true);
        t.status = "pending".into();
        assert_eq!(clearing_action(&t), Some(Action::SetCleared(true)));
        // Marked, it still waits for its bank row: only the clearing status says it is cleared.
        t.clearing_status = Some("cleared".into());
        t.clearing_marked = true;
        assert_eq!(clearing_action(&t), Some(Action::SetCleared(false)));
        t.clearing_marked = false;
        for state in ["pending", "cleared", "unknown"] {
            t.clearing_status = Some(state.into());
            assert_eq!(clearing_action(&t), None);
        }
        t.clearing_status = Some("cleared".into());
        t.clearing_marked = true;
        assert_eq!(clearing_action(&t), Some(Action::SetCleared(false)));
        assert!(
            clearing_words("cleared", "2026-12-12", true, false, false)
                .unwrap()
                .ends_with("marked cleared on Dec 12")
        );
        assert_eq!(
            clearing_words("cleared", "2026-12-12", true, true, false).unwrap(),
            "Cleared: marked cleared on Dec 12, the online sync has not seen it yet"
        );
        assert!(
            clearing_words("cleared", "2026-12-12", false, false, false)
                .unwrap()
                .contains("bank posted")
        );
        t.clearing_status = Some("not_cleared".into());
        t.void = Some(Default::default());
        assert_eq!(clearing_action(&t), None);
    }

    /// #1665: the words of the same row by whether its account has a bank feed.
    #[test]
    fn the_words_follow_the_rows_account() {
        let day = "2026-12-12";
        let words = |status: &str, marked: bool, no_feed: bool| {
            let t = Tx {
                status: "pending".into(),
                origin: "human".into(),
                clearing_status: Some(status.into()),
                clearing_date: Some(day.into()),
                clearing_marked: marked,
                ..Tx::default()
            };
            let cx = Context {
                currency: "USD",
                no_feed,
                ..Context::default()
            };
            view(&t, &cx).clearing.unwrap().1
        };
        assert_eq!(
            words("not_cleared", false, false),
            "Not cleared: in Purser since Dec 12, the online sync has not seen it yet"
        );
        assert_eq!(
            words("not_cleared", false, true),
            "Not cleared: in Purser since Dec 12"
        );
        assert_eq!(
            words("cleared", true, true),
            "Cleared: marked cleared on Dec 12"
        );
        // Nothing waits there, whatever the row says; no sentence names a bank or a sync.
        for (status, marked, waits) in [
            ("cleared", true, true),
            ("cleared", false, false),
            ("not_cleared", false, true),
        ] {
            let w = clearing_words(status, day, marked, waits, true).unwrap();
            for word in ["bank", "sync", "waiting"] {
                assert!(!w.contains(word), "{w}");
            }
        }
        // What a file left uncleared, out of the balance.
        let t = Tx {
            status: "expected".into(),
            origin: "import".into(),
            ..Tx::default()
        };
        let why = |no_feed| {
            let cx = Context {
                no_feed,
                ..Context::default()
            };
            view(&t, &cx).tags[0].why.to_string()
        };
        assert_eq!(why(true), "Not in the balance yet");
        assert!(why(false).contains("bank's transaction"));
    }
}
