//! The server's schedule reads as the Bills & income page uses them (`ScheduleOut`,
//! `ScheduleDetail`, `InstanceOut`, `CertaintyOut`, `AccountOut`, the suggestion counts, the
//! match preview, the bank text a match offers), from the server's `openapi.json`. Unknown fields are ignored and missing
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
    /// The texts of `contains` and `equals`; empty for `automatic`.
    #[serde(default)]
    pub payee_match_texts: Vec<BankText>,
    /// The one text a server of the release before the list sends instead.
    #[serde(default, skip_serializing)]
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

/// `ScheduleLineOut`: a line a matched bank transaction is split into.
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

/// The rule occurrence addressed by the forecast's evidence editor.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
pub struct Slot {
    pub schedule_id: String,
    pub occurrence_date: String,
}

/// `CertaintyOut`: how sure the amount and the date of an occurrence are, and why.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
pub struct Certainty {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slot: Option<Slot>,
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

/// `BankTextOut`: one text the bank writes on a schedule's transactions.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
pub struct BankText {
    pub text: String,
    /// Also found inside a longer word.
    #[serde(default)]
    pub anywhere: bool,
}

impl BankText {
    /// The most characters a text has (the server's limit).
    pub const MAX: usize = 200;

    /// Its letters and digits, which are what the server compares.
    pub fn size(&self) -> usize {
        self.text.chars().filter(|c| c.is_alphanumeric()).count()
    }
}

/// `MatchPreview`: the account's recent bank transactions held to the form's three criteria.
#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
pub struct MatchPreview {
    #[serde(default)]
    pub rows: Vec<MatchPreviewRow>,
    #[serde(default)]
    pub matched: i64,
    #[serde(default)]
    pub scanned: i64,
    #[serde(default)]
    pub expected_amount: Option<String>,
    #[serde(default)]
    pub amount_low: Option<String>,
    #[serde(default)]
    pub amount_high: Option<String>,
    #[serde(default)]
    pub transfer_text: Option<TransferText>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
pub struct MatchPreviewRow {
    #[serde(default)]
    pub transaction_id: String,
    pub date: String,
    #[serde(default)]
    pub payee: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    pub amount: String,
    pub bank_text_agrees: bool,
    pub amount_agrees: bool,
    pub date_agrees: bool,
    pub matches: bool,
}

/// `TransferTextOut`: what a transfer with no payee is found by.
#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
pub struct TransferText {
    pub account_name: String,
    #[serde(default)]
    pub transfer_words: bool,
}

/// The bank text a match by hand offers its schedule (`MatchBankTextOut.offer`): the schedule's
/// Bank text criterion did not take the bank transaction, so the person may add it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BankTextOffer {
    pub schedule_id: String,
    /// The occurrence that was matched, when the answer says it: two matches of one schedule
    /// confirmed together each have their own offer.
    pub expected_id: String,
    pub text: String,
    /// What the schedule is called where the match was made; "" when nothing names it.
    pub name: String,
}

impl BankTextOffer {
    pub const LABEL: &'static str = "Also match this bank text next time";

    /// The offer in a match's answer (`MatchOut`, `ActionOut`), when it has one. A server that
    /// does not send it offers nothing.
    pub fn of(answer: &serde_json::Value, name: &str) -> Option<Self> {
        let b = answer.get("bank_text")?;
        Some(BankTextOffer {
            schedule_id: b.get("schedule_id")?.as_str()?.to_string(),
            expected_id: answer
                .get("expected_id")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string(),
            text: b.get("offer")?.as_str()?.to_string(),
            name: name.trim().to_string(),
        })
    }

    /// The label where nothing beside the offer names its schedule; [`Self::LABEL`] on the
    /// schedule's own card.
    pub fn label_with_name(&self) -> String {
        if self.name.is_empty() {
            return Self::LABEL.into();
        }
        format!("Also match this bank text for {} next time", self.name)
    }

    /// The request that adds `text`, the offered one or what the person made of it: (path, body)
    /// of a PATCH.
    pub fn request(&self, text: &str) -> (String, serde_json::Value) {
        (
            format!("/schedules/{}", self.schedule_id),
            serde_json::json!({"add_payee_match_text": text}),
        )
    }

    /// What is said once `text` is added.
    pub fn added(&self, text: &str) -> String {
        if self.name.is_empty() {
            return format!("Now also matches the bank text {text}.");
        }
        format!("{} now also matches the bank text {text}.", self.name)
    }
}

/// `ActionOut` (Enter, Skip): `status` is `expected` while a proposed match waits for review.
#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
pub struct ActionOut {
    #[serde(default)]
    pub status: String,
}

/// A split transaction offered by "Use a transaction's split…" (`TransactionOut`).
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
