//! The server's schedule reads as the Bills & income page uses them (`ScheduleOut`,
//! `ScheduleDetail`, `InstanceOut`, `CertaintyOut`, `AccountOut`, the suggestion counts, the
//! payee-match preview), from the server's `openapi.json`. Unknown fields are ignored and missing
//! optional ones default, so a newer server in the version window still reads. Money stays a
//! decimal string.

use serde::{Deserialize, Serialize};

fn usd() -> String {
    "USD".into()
}
fn exact() -> String {
    "exact".into()
}
fn fixed() -> String {
    "fixed".into()
}
fn expected() -> String {
    "expected".into()
}

/// `ScheduleOut`: one scheduled transaction.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
pub struct Schedule {
    pub id: String,
    pub account_id: String,
    #[serde(default)]
    pub amount: Option<String>,
    #[serde(default = "exact")]
    pub amount_match: String,
    #[serde(default = "fixed")]
    pub amount_type: String,
    #[serde(default)]
    pub autopost_policy: String,
    #[serde(default)]
    pub category_path: Option<String>,
    #[serde(default)]
    pub counterparty_account_id: Option<String>,
    #[serde(default = "usd")]
    pub currency: String,
    #[serde(default = "fixed")]
    pub date_type: String,
    #[serde(default)]
    pub difference_target: Option<String>,
    pub dtstart: String,
    #[serde(default)]
    pub ended_at: Option<String>,
    #[serde(default)]
    pub ends_on: Option<String>,
    #[serde(default)]
    pub estimate_basis: Option<String>,
    #[serde(default)]
    pub later_estimate: Option<String>,
    #[serde(default)]
    pub later_window: Option<i64>,
    #[serde(default)]
    pub lines: Vec<ScheduleLine>,
    #[serde(default)]
    pub match_days: Option<i64>,
    #[serde(default)]
    pub memo: Option<String>,
    pub name: String,
    #[serde(default)]
    pub next_due: Option<String>,
    #[serde(default)]
    pub on_difference: Option<String>,
    #[serde(default)]
    pub once: bool,
    #[serde(default)]
    pub payee: Option<String>,
    #[serde(default)]
    pub payee_match: Option<String>,
    #[serde(default)]
    pub payee_match_text: Option<String>,
    #[serde(default)]
    pub payment_amount: Option<String>,
    pub rrule: String,
    #[serde(default)]
    pub source: String,
    pub status: String,
    #[serde(default)]
    pub within_amount: Option<String>,
    #[serde(default)]
    pub within_percent: Option<String>,
}

/// `ScheduleLineOut`: a split line a settled occurrence's bank row is divided into.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
pub struct ScheduleLine {
    pub amount: String,
    #[serde(default)]
    pub category: Option<String>,
    #[serde(default)]
    pub from_loan_terms: bool,
    #[serde(default)]
    pub memo: Option<String>,
    #[serde(default)]
    pub takes_difference: bool,
}

/// `ScheduleDetail`: a schedule with its live and recently matched occurrences.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
pub struct ScheduleDetail {
    #[serde(flatten)]
    pub schedule: Schedule,
    #[serde(default)]
    pub instances: Vec<Instance>,
    #[serde(default)]
    pub matched_instances: Vec<Instance>,
}

/// `InstanceOut`: one occurrence (an expected transaction, or one already entered).
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
pub struct Instance {
    pub transaction_id: String,
    #[serde(default)]
    pub amount: Option<String>,
    #[serde(default = "fixed")]
    pub basis: String,
    #[serde(default)]
    pub certainty: Option<Certainty>,
    pub date: String,
    #[serde(default)]
    pub minimum_due: Option<String>,
    #[serde(default)]
    pub occurrence_date: Option<String>,
    #[serde(default)]
    pub overdue: bool,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default)]
    pub statement_balance: Option<String>,
    #[serde(default)]
    pub statement_date: Option<String>,
    /// `expected`, or `pending` once entered. The server before 2026.12.5 does not send it: its
    /// live instances are all expected.
    #[serde(default = "expected")]
    pub status: String,
}

/// `CertaintyOut`: how sure the amount and the date of an occurrence are, and why.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
pub struct Certainty {
    pub status: String,
    #[serde(default)]
    pub amount_estimated: bool,
    #[serde(default)]
    pub date_estimated: bool,
    pub amount: Dimension,
    pub date: Dimension,
    #[serde(default)]
    pub original: Option<Original>,
    #[serde(default)]
    pub actual: Option<Actual>,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
pub struct Dimension {
    #[serde(default)]
    pub state: String,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub as_of: Option<String>,
    #[serde(default)]
    pub note: Option<String>,
    #[serde(default)]
    pub evidence_value: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
pub struct Original {
    pub amount: String,
    #[serde(default)]
    pub amount_basis: String,
    #[serde(default)]
    pub as_of: String,
    #[serde(default)]
    pub backfilled: bool,
    pub date: String,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
pub struct Actual {
    #[serde(default)]
    pub amount: Option<String>,
    pub date: String,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub variance: Option<Variance>,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
pub struct Variance {
    pub amount: String,
    pub days: i64,
}

/// `AccountOut`, the fields this page uses (categories are accounts too: `GET /categories`).
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
pub struct Account {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub path: String,
    #[serde(rename = "type", default)]
    pub account_type: String,
    #[serde(default)]
    pub is_virtual: bool,
    #[serde(default)]
    pub closed_at: Option<String>,
    #[serde(default)]
    pub statement_close_day: Option<i64>,
    #[serde(default = "usd")]
    pub currency: String,
}

/// `SuggestionCountsOut`, the open total.
#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
pub struct SuggestionCounts {
    #[serde(default)]
    pub total: i64,
}

/// `DetectResult`.
#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
pub struct DetectResult {
    #[serde(default)]
    pub created: i64,
    #[serde(default)]
    pub refreshed: i64,
}

/// `PayeeMatchPreview`: the account's recent bank descriptions and which a payee rule takes.
#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
pub struct PayeePreview {
    #[serde(default)]
    pub rows: Vec<PayeePreviewRow>,
    #[serde(default)]
    pub matched: i64,
    #[serde(default)]
    pub scanned: i64,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
pub struct PayeePreviewRow {
    #[serde(default)]
    pub payee: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    pub last_date: String,
    #[serde(default)]
    pub count: i64,
    #[serde(default)]
    pub matches: Option<bool>,
}

/// `ActionOut` (Enter, Skip): `status` is `expected` while a proposed match waits for review.
#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
pub struct ActionOut {
    #[serde(default)]
    pub status: String,
}

/// A split transaction offered by "Use a transaction's lines…" (`TransactionOut`).
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
pub struct SplitRow {
    pub id: String,
    pub date: String,
    #[serde(default)]
    pub amount: Option<String>,
    #[serde(default)]
    pub split_lines: Option<i64>,
}

/// `TransactionDetail.split.lines`, for copying a split's lines.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
pub struct SplitLineOut {
    pub target: String,
    pub amount: String,
    #[serde(default)]
    pub memo: Option<String>,
    #[serde(default)]
    pub takes_difference: bool,
}

/// Parse a list that is either a bare array or a page (`{"items": [...]}`).
pub fn list<T: for<'de> Deserialize<'de>>(v: &serde_json::Value) -> Option<Vec<T>> {
    let items = match v {
        serde_json::Value::Array(_) => v.clone(),
        serde_json::Value::Object(o) => o.get("items")?.clone(),
        _ => return None,
    };
    serde_json::from_value(items).ok()
}
