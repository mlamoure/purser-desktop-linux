//! The server's reads and answers Needs attention uses, as `openapi.json` names them (server
//! main). Money stays a decimal string; fields a newer server adds are ignored and fields an
//! older one leaves out take their defaults, so a read never fails on a field the page does not
//! show.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// `GET /attention/summary` (`AttentionSummaryOut`): the types, their words, levels and counts.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct Summary {
    #[serde(default)]
    pub counted: u32,
    #[serde(default)]
    pub levels: Vec<Level>,
    #[serde(default)]
    pub types: Vec<AttentionType>,
    #[serde(default)]
    pub uncategorized_days: u32,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct Level {
    pub key: String,
    pub title: String,
    #[serde(default)]
    pub help: String,
    #[serde(default)]
    pub count: u32,
    #[serde(default)]
    pub counted: u32,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct AttentionType {
    pub key: String,
    pub title: String,
    pub level: String,
    #[serde(default)]
    pub help: String,
    #[serde(default)]
    pub count: u32,
    #[serde(default)]
    pub counted: u32,
    #[serde(default)]
    pub kinds: Vec<KindCount>,
    #[serde(default)]
    pub legacy_keys: Vec<String>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct KindCount {
    pub kind: String,
    #[serde(default)]
    pub count: u32,
}

/// One row of `GET /matching/unmatched?direction=expected` (`UnmatchedOut`): a late bill or an
/// unmatched entry, as its `attention` says.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct Bill {
    pub transaction_id: String,
    #[serde(default)]
    pub account_id: Option<String>,
    #[serde(default)]
    pub account_name: Option<String>,
    #[serde(default)]
    pub aging_days: i64,
    #[serde(default)]
    pub amount: Option<String>,
    #[serde(default)]
    pub amount_estimated: Option<bool>,
    #[serde(default)]
    pub attention: Option<String>,
    #[serde(default)]
    pub connected: Option<bool>,
    pub date: String,
    #[serde(default)]
    pub date_estimated: Option<bool>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub flow: Option<String>,
    #[serde(default)]
    pub hand_entry: bool,
    #[serde(default)]
    pub one_time: Option<bool>,
    #[serde(default)]
    pub payee: Option<String>,
    #[serde(default)]
    pub pending: bool,
    #[serde(default)]
    pub schedule_id: Option<String>,
    #[serde(default)]
    pub schedule_status: Option<String>,
}

/// `GET /expected/{id}` (`ExpectedOut`): the row as an action panel needs it.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct Expected {
    pub transaction_id: String,
    #[serde(default)]
    pub account_name: Option<String>,
    #[serde(default)]
    pub amount: Option<String>,
    #[serde(default)]
    pub can_match: bool,
    #[serde(default)]
    pub counterparty_name: Option<String>,
    pub date: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default = "payment")]
    pub flow: String,
    pub ledger_today: String,
    #[serde(default)]
    pub next_date: Option<String>,
    #[serde(default)]
    pub open: bool,
    #[serde(default)]
    pub payee: Option<String>,
    #[serde(default)]
    pub recurring: bool,
    #[serde(default)]
    pub resolution: Option<Resolution>,
}

fn payment() -> String {
    "payment".into()
}

/// What settled a row that is no longer open (`ResolutionOut`).
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct Resolution {
    pub kind: String,
    #[serde(default)]
    pub amount: Option<String>,
    #[serde(default)]
    pub auto: Option<bool>,
    #[serde(default)]
    pub date: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub payee: Option<String>,
}

/// `GET /expected/{id}/candidates` (`CandidatesOut`).
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct Candidates {
    #[serde(default)]
    pub automatic_days: i64,
    #[serde(default)]
    pub days: i64,
    #[serde(default)]
    pub rows: Vec<Candidate>,
    #[serde(default)]
    pub truncated: bool,
    #[serde(default)]
    pub wider_days: Option<i64>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct Candidate {
    pub transaction_id: String,
    #[serde(default)]
    pub account_name: String,
    pub amount: String,
    #[serde(default)]
    pub amount_difference: String,
    pub date: String,
    #[serde(default)]
    pub days_apart: i64,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default = "yes")]
    pub in_automatic_window: bool,
    #[serde(default)]
    pub payee: Option<String>,
}

fn yes() -> bool {
    true
}

/// An `/expected/{id}/…` action's answer (`ActionOut`).
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct ActionOut {
    #[serde(default)]
    pub remind_on: Option<String>,
}

/// One suggestion card (`SuggestionOut`). `draft` and `evidence_summary` are per kind; the card
/// reads them with [`Suggestion::draft_str`] and friends.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct Suggestion {
    pub id: String,
    pub kind: String,
    #[serde(default)]
    pub headline: String,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub confidence: Option<String>,
    #[serde(default)]
    pub seen_count: u32,
    #[serde(default)]
    pub draft: Value,
    #[serde(default)]
    pub evidence_summary: Value,
    #[serde(default)]
    pub evidence: Option<Value>,
    #[serde(default)]
    pub status: String,
}

impl Suggestion {
    pub fn draft_str(&self, key: &str) -> Option<&str> {
        self.draft.get(key).and_then(Value::as_str)
    }
    pub fn summary_str(&self, key: &str) -> Option<&str> {
        self.evidence_summary.get(key).and_then(Value::as_str)
    }
}

/// `POST /suggestions/{id}/decide` (`DecisionOut`), the parts the page acts on.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct DecisionOut {
    #[serde(default)]
    pub amount_match_offer: Option<AmountMatchOffer>,
    #[serde(default)]
    pub price_change_offer: Option<PriceChangeOffer>,
    #[serde(default)]
    pub projected_matches: Option<u32>,
    #[serde(default)]
    pub rule: Option<RuleRef>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct AmountMatchOffer {
    pub schedule_id: String,
    #[serde(default)]
    pub suggested_percent: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct PriceChangeOffer {
    pub schedule_id: String,
    pub from_amount: String,
    pub to_amount: String,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct RuleRef {
    pub id: String,
}

/// `GET /transactions/review-summary` (`ReviewSummary`).
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct ReviewSummary {
    #[serde(default)]
    pub accounts: Vec<ReviewAccount>,
    #[serde(default)]
    pub uncategorized_other: UncategorizedOther,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct ReviewAccount {
    pub account_id: String,
    pub name: String,
    #[serde(default)]
    pub uncategorized: u32,
    #[serde(default)]
    pub reconciliation_adjustments: u32,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct UncategorizedOther {
    #[serde(default)]
    pub count: u32,
    #[serde(default)]
    pub oldest_date: Option<String>,
    #[serde(default)]
    pub newest_date: Option<String>,
    /// The search (`GET /transactions q`) that lists these rows: "Show them".
    #[serde(default)]
    pub q: String,
}

/// `GET /matching/auto-confirmed` (`RuleConfirmedOut`).
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct RuleConfirmed {
    pub match_id: String,
    #[serde(default)]
    pub account_name: String,
    pub decided_at: String,
    pub expected_amount: String,
    pub expected_date: String,
    #[serde(default)]
    pub label: String,
    pub posted_amount: String,
    pub posted_date: String,
}

/// `GET /suggestions/attached-automatically` (`AttachedAutomaticallyOut`).
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct Attached {
    pub suggestion_id: String,
    #[serde(default)]
    pub account_name: String,
    pub decided_at: String,
    #[serde(default)]
    pub label: String,
    pub posted_amount: String,
    pub posted_date: String,
    pub split_date: String,
}

/// `POST /attention/dismiss` (`DismissOut`).
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct DismissOut {
    #[serde(default)]
    pub dismissed: Option<u32>,
    #[serde(default)]
    pub hidden: Option<bool>,
    #[serde(default)]
    pub until: Option<String>,
}

/// `GET /merges` (`SplitEntriesOut`): one destination account's waiting split entries.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct SplitEntries {
    pub account_id: String,
    #[serde(default)]
    pub account_name: String,
    #[serde(default)]
    pub combinations: Vec<Combination>,
    #[serde(default)]
    pub entries: Vec<CombinationEntry>,
    #[serde(default)]
    pub rows: Vec<MergeRow>,
    #[serde(default)]
    pub undone: Vec<Value>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct Combination {
    pub row: MergeRow,
    #[serde(default)]
    pub entries: Vec<CombinationEntry>,
    #[serde(default)]
    pub total: String,
    #[serde(default)]
    pub difference: String,
    #[serde(default)]
    pub same_payee: bool,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct MergeRow {
    pub transaction_id: String,
    pub amount: String,
    pub date: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub status: String,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
pub struct CombinationEntry {
    pub transaction_id: String,
    pub line: i64,
    #[serde(default)]
    pub amount: String,
    #[serde(default)]
    pub date: Option<String>,
    #[serde(default)]
    pub days_from_row: i64,
    #[serde(default)]
    pub memo: Option<String>,
    #[serde(default)]
    pub payee: Option<String>,
}

/// `POST /merges` (`MergeOut`), the parts the page says.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct MergeOut {
    #[serde(default)]
    pub amount: String,
    #[serde(default)]
    pub date: Option<String>,
    #[serde(default)]
    pub dry_run: bool,
    #[serde(default)]
    pub entries: Vec<Value>,
    #[serde(default)]
    pub rows: Vec<Value>,
}

/// `GET /connections/inventory` (`InventoryConnectionOut`).
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct Connection {
    #[serde(default)]
    pub connection_id: Option<String>,
    #[serde(default)]
    pub access_refused: Option<String>,
    #[serde(default)]
    pub logins: Vec<Login>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct Login {
    #[serde(default)]
    pub conn_id: Option<String>,
    #[serde(default)]
    pub institution: Option<String>,
    #[serde(default)]
    pub action: Option<String>,
    #[serde(default)]
    pub issue: Option<LoginIssue>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct LoginIssue {
    #[serde(default)]
    pub message: Option<String>,
}

/// `GET /rules` (`RuleOut`), the parts "Rules to closed accounts" shows.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct Rule {
    pub id: String,
    #[serde(default)]
    pub action: String,
    #[serde(default)]
    pub predicate: String,
    #[serde(default)]
    pub state: String,
    #[serde(default)]
    pub target_closed: bool,
}

/// `POST /matching/link-preview` (`LinkPreviewOut`).
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct LinkPreview {
    #[serde(default)]
    pub automatic: bool,
    #[serde(default)]
    pub covered_by: Option<CoveringRule>,
    #[serde(default)]
    pub earlier: Option<u32>,
    #[serde(default)]
    pub later: Option<u32>,
    #[serde(default)]
    pub reason: LinkReason,
    #[serde(default)]
    pub repeats: bool,
    #[serde(default)]
    pub rule: Option<LinkRuleDraft>,
    #[serde(default)]
    pub start: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct CoveringRule {
    #[serde(default)]
    pub sentence: Option<String>,
    #[serde(default)]
    pub state: String,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct LinkReason {
    #[serde(default)]
    pub linked_before: u32,
    #[serde(default)]
    pub would_link: u32,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct LinkRuleDraft {
    #[serde(default)]
    pub sentence: String,
}

/// One of the person's accounts, for the Account filter (`GET /accounts`).
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct AccountRef {
    pub id: String,
    pub name: String,
    /// The ledger path a suggestion's draft names the account by.
    #[serde(default)]
    pub path: String,
}

pub use crate::register::wire::ProposedMatch;

/// One category of `GET /categories`: the path a draft names it by, and its name.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct CategoryRef {
    pub path: String,
    pub name: String,
}

/// A posted row the "Pick the right one" list offers (`GET /transactions`).
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct PostedRow {
    pub id: String,
    pub date: String,
    pub amount: String,
    #[serde(default)]
    pub payee: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub schedule_id: Option<String>,
    #[serde(default)]
    pub securities_trade: Option<bool>,
    #[serde(default)]
    pub value_change: Option<bool>,
    #[serde(default)]
    pub starting_balance: Option<bool>,
}

/// An error body: FastAPI's `{"detail": …}`, a string or a structured detail.
pub fn error_detail(body: &Value) -> String {
    match body.get("detail") {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Object(o)) => o
            .get("message")
            .and_then(Value::as_str)
            .map(String::from)
            .unwrap_or_else(|| Value::Object(o.clone()).to_string()),
        Some(Value::Array(a)) => a
            .iter()
            .filter_map(|e| e.get("msg").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join("; "),
        _ => match body {
            Value::String(s) if !s.is_empty() => s.clone(),
            _ => "the server refused the request".into(),
        },
    }
}

/// A 409 from an `/expected/{id}/…` action: the row is no longer open, and what settled it.
pub fn settled_detail(body: &Value) -> Option<(String, Resolution)> {
    let d = body.get("detail")?;
    if d.get("code").and_then(Value::as_str) != Some("expected_settled") {
        return None;
    }
    let message = d.get("message").and_then(Value::as_str).unwrap_or_default();
    let resolution = serde_json::from_value(d.get("resolution")?.clone()).ok()?;
    Some((message.to_string(), resolution))
}
