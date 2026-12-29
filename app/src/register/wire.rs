//! The register's reads as the server sends them (`openapi.json` of the supported release):
//! `GET /transactions` (`SearchPage` of `TransactionOut`), `GET /accounts/{id}`
//! (`AccountDetailOut` with its `bank_snapshot`) and `GET /transactions/{id}/history`
//! (`TransactionHistory`). Only the fields the page shows; money stays a decimal string.

use crate::data::{Cleared, Row};
use crate::money::Amount;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// One `TransactionOut`.
#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct Tx {
    pub id: String,
    pub date: String,
    pub payee: Option<String>,
    /// The bank's text (or a file's); not shown on the row, read in its History (purser#1487).
    pub description: Option<String>,
    /// The person's (or an agent's) own note: the row's second line (purser#1487).
    pub memo: Option<String>,
    /// The signed sum of the row's postings to the register's account.
    pub amount: Option<String>,
    /// The running balance; none on an expected row or an entry waiting for its bank row.
    pub balance: Option<String>,
    pub status: String,
    pub origin: String,
    pub account_path: Option<String>,
    pub category_path: Option<String>,
    pub category_source: Option<String>,
    pub clearing_status: Option<String>,
    pub clearing_date: Option<String>,
    pub clearing_marked: bool,
    pub is_transfer: bool,
    pub transfer_account_path: Option<String>,
    pub transfer_editable: bool,
    pub has_linked_originals: bool,
    pub schedule_id: Option<String>,
    pub schedule_pinned: bool,
    pub needs_review: bool,
    pub review_reason: Option<String>,
    pub split_lines: u32,
    pub split_brief: Vec<SplitBrief>,
    pub split_account_path: Option<String>,
    pub split_entry: Option<String>,
    pub split_unbacked: bool,
    pub split_card_id: Option<String>,
    /// The open split card's lines and where they come from: a recommended split
    /// (purser#1486); none while a match is proposed for the row.
    pub split_card: Option<SplitCardOut>,
    /// The schedule this row is an occurrence of, or one of whose occurrences it paid
    /// (purser#1485).
    pub schedule: Option<ScheduleBrief>,
    /// The row's open transfer card: its Recommended transfer (purser#1491, server decision
    /// 417), in the candidate list's shape with its card's `suggestion_id`.
    pub transfer_card: Option<TransferCandidate>,
    pub merge: Option<Value>,
    pub void: Option<VoidOut>,
    pub value_change: bool,
    pub money_put_in: bool,
    pub opening_balance: bool,
    pub starting_balance: bool,
    pub balance_adjustment: bool,
    pub securities_trade: bool,
    pub securities_trade_locked: bool,
    pub remainder_amount: Option<String>,
    pub waiting_for_bank: Option<bool>,
    pub unmatched: Option<String>,
}

/// `SplitBriefLine`: a split's line as a list row carries it.
#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct SplitBrief {
    pub target: String,
    pub amount: String,
    /// An account line no bank row settles yet (a split entry waiting on its account).
    pub unbacked: bool,
}

/// `VoidOut`: what voided a row.
#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct VoidOut {
    pub note: Option<String>,
    pub amount: Option<String>,
}

impl Tx {
    /// The money moved on the register's account (zero when the server sent none).
    pub fn amount_or_zero(&self) -> Amount {
        self.amount
            .as_deref()
            .and_then(Amount::parse)
            .unwrap_or_else(|| Amount::parse("0").expect("zero parses"))
    }

    /// Money in.
    pub fn credit(&self) -> bool {
        crate::bills::rows::sign(self.amount.as_deref().unwrap_or("0")) > 0
    }

    pub fn voided(&self) -> bool {
        self.void.is_some()
    }

    /// The register's core row: what the agent's anchors, the glow and Orca use.
    pub fn row(&self, shown_name: &str) -> Row {
        Row {
            id: self.id.clone(),
            date: self.date.clone(),
            payee: shown_name.to_string(),
            amount: self.amount_or_zero(),
            cleared: match self.clearing_status.as_deref() {
                Some("cleared") => Cleared::Cleared,
                Some("pending") => Cleared::Pending,
                Some(_) => Cleared::NotCleared,
                None => Cleared::from_status(&self.status),
            },
        }
    }

    /// A manual entry made ahead of the bank (the web's `isHandEntry`): an expected or pending
    /// row no schedule made that a person or an agent entered.
    pub fn hand_entry(&self) -> bool {
        (self.status == "expected" || (self.status == "pending" && !self.is_transfer))
            && self.schedule_id.is_none()
            && (self.origin == "human" || self.origin == "agent")
    }
}

/// `SearchPage`: one page of `GET /transactions`.
#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct TxPage {
    pub items: Vec<Tx>,
    pub total: usize,
    pub limit: usize,
    pub offset: usize,
    pub did_you_mean: Option<String>,
    /// The answer has a `next_cursor`, null or not: this server also sorts (`sort`,
    /// `direction`; both came in one release). An older one ignores the two, so its lists offer
    /// no sorting rather than an arrow over rows in another order.
    #[serde(
        rename = "next_cursor",
        deserialize_with = "present",
        skip_serializing_if = "std::ops::Not::not"
    )]
    pub sorts: bool,
}

fn present<'de, D: serde::Deserializer<'de>>(d: D) -> Result<bool, D::Error> {
    serde::de::IgnoredAny::deserialize(d).map(|_| true)
}

/// `AccountDetailOut`: the fields the account page shows.
#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct AccountDetail {
    pub id: String,
    pub name: String,
    pub path: String,
    #[serde(rename = "type")]
    pub account_type: String,
    pub currency: Option<String>,
    pub balance: Option<String>,
    pub closed_at: Option<String>,
    pub hidden_at: Option<String>,
    pub is_virtual: bool,
    pub connection_id: Option<String>,
    pub feed_provider: Option<String>,
    pub min_balance: Option<String>,
    pub statement_close_day: Option<i64>,
    pub credit_limit: Option<String>,
    pub holdings_source: Option<String>,
    pub today_balance: Option<String>,
    pub bank_snapshot: Option<BankSnapshot>,
    /// A hand-valued asset's kind (its icon and type name, purser#1489).
    pub asset: Option<AssetKind>,
    /// An investment account's kind and tax type (decision 336), the header's two pills.
    pub investment_kind: Option<String>,
    pub tax_treatment: Option<String>,
    /// "postings+holdings": the balance is the cash plus the holdings' value, said under it.
    pub balance_method: Option<String>,
    pub postings_balance: Option<String>,
    pub balance_as_of: Option<String>,
}

/// `AccountDetailOut.asset`: the field the header reads.
#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct AssetKind {
    pub kind: Option<String>,
}

/// Whether an account answer (`GET /accounts/{id}`, `GET /accounts`) has a bank feed: only its
/// `feed_provider` says so. `connection_id` is null for a sign-in without the administrator's
/// scope, and an account without a feed has clearing marks and a `register_balance` too.
pub fn has_feed(account: &Value) -> bool {
    account["feed_provider"]
        .as_str()
        .is_some_and(|p| !p.is_empty())
}

/// Whether an entry on an account waits for that account's own bank row: it has a feed, and is
/// not a loan or property, whose feed reports a balance (the web's `sendsOwnRows`; server
/// decisions 406 and 469).
fn sends_own_rows(fed: bool, account_type: &str) -> bool {
    fed && !matches!(account_type, "loan" | "property")
}

/// The account types whose transactions are cleared one by one: Reconcile lists them.
pub fn clears(account_type: &str) -> bool {
    matches!(
        account_type,
        "checking" | "savings" | "cash" | "credit_card"
    )
}

/// An open account of those types without a bank feed: a transaction there is cleared once a
/// person marks it (server #1665).
pub fn cleared_by_hand(account: &Value) -> bool {
    clears(account["type"].as_str().unwrap_or_default())
        && account["closed_at"].is_null()
        && !has_feed(account)
}

impl AccountDetail {
    /// [`has_feed`] of the typed answer.
    pub fn has_feed(&self) -> bool {
        self.feed_provider.as_deref().is_some_and(|p| !p.is_empty())
    }

    /// [`sends_own_rows`] of the typed answer.
    pub fn sends_own_rows(&self) -> bool {
        sends_own_rows(self.has_feed(), &self.account_type)
    }

    /// A loan or property with a feed: an entry there waits for no bank row, and stays pending
    /// so that one can still match it (the web's `staysPending`; server decision 469).
    pub fn stays_pending(&self) -> bool {
        self.has_feed() && !self.sends_own_rows()
    }

    pub fn currency(&self) -> &str {
        self.currency.as_deref().unwrap_or("USD")
    }

    /// A new row can be added: an open, real account.
    pub fn can_add(&self) -> bool {
        self.closed_at.is_none() && !self.is_virtual
    }
}

/// `BankSnapshot`: the online balance and how it compares.
#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct BankSnapshot {
    /// "ok", or why there is no usable online balance ("not_connected": no bank feed).
    pub status: String,
    pub balance: Option<String>,
    pub balance_at: Option<String>,
    pub balance_date: Option<String>,
    pub available_balance: Option<String>,
    pub currency: Option<String>,
    pub freshness: String,
    pub age_days: Option<i64>,
    pub comparison: Option<Figures>,
    pub comparison_unavailable: Option<String>,
    pub register_balance: Option<Figures>,
}

impl BankSnapshot {
    /// The comparison's figures, else the register's own.
    pub fn figures(&self) -> Option<&Figures> {
        self.comparison.as_ref().or(self.register_balance.as_ref())
    }
}

/// `BankComparison` (all of it) or `RegisterBalance` (the first eight fields).
#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct Figures {
    pub purser_balance: String,
    pub cleared_balance: String,
    pub pending_at_bank_count: i64,
    pub pending_at_bank_total: String,
    pub uncleared_count: i64,
    pub uncleared_total: String,
    pub not_cleared_count: i64,
    pub not_cleared_total: String,
    /// Comparison only: Purser balance minus the online balance.
    pub difference: Option<String>,
    pub unexplained_difference: Option<String>,
    /// Investment accounts use the bank's holdings values from the same fetch.
    pub cash_balance: Option<String>,
    pub holdings_value: Option<String>,
}

/// `TransactionHistory`: who made a row, how and when, and the changes since.
#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct History {
    pub can_open_audit_log: bool,
    pub created: Option<HistoryCreated>,
    pub changes: Vec<HistoryChange>,
    pub may_be_incomplete: bool,
    pub retention_days: i64,
    pub next_cursor: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct HistoryActor {
    pub kind: String,
    pub is_you: bool,
    pub user: Option<HistoryUser>,
    pub token: Option<HistoryToken>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct HistoryUser {
    pub name: String,
    pub is_you: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct HistoryToken {
    pub name: String,
    pub revoked_at: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct HistoryChange {
    pub request_id: Option<String>,
    pub at: String,
    pub action: String,
    pub label: String,
    pub detail: Option<String>,
    pub actor: HistoryActor,
    pub channel: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct HistoryCreated {
    pub at: String,
    /// The row's text from where it came: the bank's, a file's, or what was typed into an
    /// older manual transaction (purser#1487).
    pub bank_text: Option<String>,
    pub source: String,
    pub actor: Option<HistoryActor>,
    pub channel: Option<String>,
    pub feed: Option<HistoryFeed>,
    pub file: Option<HistoryFile>,
    pub purser: Option<HistoryPurser>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct HistoryFeed {
    pub connection: Option<String>,
    pub provider: String,
    pub synced_at: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct HistoryFile {
    pub format: String,
    pub imported_at: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct HistoryPurser {
    pub label: Option<String>,
}

/// `TransferCandidateOut`: a pair of rows that looks like one transfer.
#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct TransferCandidate {
    pub outgoing_id: String,
    pub incoming_id: String,
    pub amount: String,
    pub date_gap_days: i64,
    pub outgoing_description: Option<String>,
    pub incoming_description: Option<String>,
    pub outgoing_account_name: Option<String>,
    pub incoming_account_name: Option<String>,
    pub outgoing_date: Option<String>,
    pub incoming_date: Option<String>,
    pub suggestion_id: Option<String>,
}

/// `MatchOut`: a proposed match of a bank row to an expected row. The register's Recommended
/// match and Needs attention's match card both read it.
#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct ProposedMatch {
    pub id: String,
    pub expected_id: String,
    pub posted_id: String,
    pub expected_payee: Option<String>,
    pub expected_description: Option<String>,
    pub expected_amount: Option<String>,
    pub expected_date: Option<String>,
    /// The schedule the expected row is an occurrence of (purser#1486).
    pub schedule_name: Option<String>,
    /// The category the row takes when matched, or its lines.
    pub expected_category: Option<String>,
    pub expected_lines: Vec<TargetLine>,
    /// The bank row's amount less the expected one.
    pub variance: Option<String>,
    /// What the bank row is recorded as when the match is confirmed (purser#1573): one
    /// category, or lines. A server before it sends no lines at all (`None`), and the preview
    /// shows the schedule's own category or lines instead.
    pub recorded_category: Option<String>,
    pub recorded_lines: Option<Vec<RecordedLine>>,
    /// The expected amount on the bank row's account.
    pub expected_row_amount: Option<String>,
    /// The match does not split the row by itself: the lines are what its split card proposes.
    pub asks_first: bool,
}

/// `RecordedLineOut`: one line the bank row is recorded with.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub struct RecordedLine {
    pub target: String,
    pub amount: String,
    /// The difference from the schedule, on the line that takes it.
    pub difference: Option<String>,
    /// That line's scheduled amount; `None` when the line was added for the difference.
    pub scheduled_amount: Option<String>,
}

/// One line of a recommended split or a match's expected split: a category path or
/// `[account path]`, and its amount in the row's own sign.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub struct TargetLine {
    pub target: String,
    pub amount: String,
}

/// `SplitCardOut`: an open split card on a row (a recommended split, purser#1486).
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub struct SplitCardOut {
    pub id: String,
    pub lines: Vec<TargetLine>,
    /// The split the lines were copied from: its date and its amount on this account.
    pub copied_from_date: Option<String>,
    pub copied_from_amount: Option<String>,
    pub payee: Option<String>,
    /// The schedule whose lines the card applies.
    pub schedule: Option<String>,
}

/// `ScheduleBrief`: a schedule as a row names it (purser#1485).
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub struct ScheduleBrief {
    pub id: String,
    pub name: String,
    /// How often it repeats, in words: "monthly", "every 2 weeks".
    pub cadence: String,
}

/// A category or account as `GET /categories` and `GET /accounts` answer (`AccountOut`).
#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct Named {
    pub id: String,
    pub name: String,
    pub path: String,
    #[serde(rename = "type")]
    pub account_type: String,
    pub is_virtual: bool,
    pub closed_at: Option<String>,
    /// Who sends its transactions; `None` without a bank feed.
    pub feed_provider: Option<String>,
}

impl Named {
    /// [`has_feed`] of the typed answer.
    pub fn has_feed(&self) -> bool {
        self.feed_provider.as_deref().is_some_and(|p| !p.is_empty())
    }

    /// [`sends_own_rows`] of the typed answer.
    pub fn sends_own_rows(&self) -> bool {
        sends_own_rows(self.has_feed(), &self.account_type)
    }

    /// As [`AccountDetail::stays_pending`].
    pub fn stays_pending(&self) -> bool {
        self.has_feed() && !self.sends_own_rows()
    }
}

/// A list read that answers a bare array or a page (`{"items": [...]}`).
pub fn list<T: for<'de> Deserialize<'de>>(v: &Value) -> Vec<T> {
    let items = v.get("items").unwrap_or(v);
    serde_json::from_value(items.clone()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// #1665: only `feed_provider` says an account has a bank feed.
    #[test]
    fn an_account_is_cleared_by_hand_without_a_feed_provider() {
        let account = |kind: &str| json!({"type": kind, "feed_provider": null, "closed_at": null});
        for kind in ["checking", "savings", "cash", "credit_card"] {
            assert!(cleared_by_hand(&account(kind)), "{kind}");
        }
        for kind in ["brokerage", "loan", "property", ""] {
            assert!(!cleared_by_hand(&account(kind)), "{kind}");
        }
        let mut a = account("savings");
        // Marks and figures say nothing about a feed.
        a["bank_snapshot"] = json!({"status": "not_connected", "register_balance": {}});
        assert!(cleared_by_hand(&a));
        a["closed_at"] = json!("2026-09-01T00:00:00Z");
        assert!(!cleared_by_hand(&a));
        // A sign-in without the administrator's scope reads no connection.
        let mut fed = account("checking");
        fed["feed_provider"] = json!("simplefin");
        fed["connection_id"] = Value::Null;
        assert!(has_feed(&fed) && !cleared_by_hand(&fed));
        let detail: AccountDetail = serde_json::from_value(fed.clone()).unwrap();
        let named: Named = serde_json::from_value(fed).unwrap();
        assert!(detail.has_feed() && named.has_feed());
    }
}
