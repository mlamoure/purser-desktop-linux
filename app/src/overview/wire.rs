//! The Overview's reads as the app receives them (server `openapi.json`): only the fields the
//! page shows. Money stays a decimal string.

use serde::Deserialize;

/// `GET /transactions` (`SearchPage`).
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct TxnPage {
    #[serde(default)]
    pub items: Vec<Txn>,
    #[serde(default)]
    pub total: u32,
}

/// One split line in a list read (`SplitBriefLine`): `target` is a category path or an
/// `[account.path]`.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct SplitBrief {
    pub target: String,
    pub amount: String,
    #[serde(default)]
    pub unbacked: bool,
}

/// One `TransactionOut`, the fields Coming up and Recent transactions show.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct Txn {
    pub id: String,
    pub date: String,
    #[serde(default)]
    pub payee: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    /// The person's note: a row's second line (purser#1487).
    #[serde(default)]
    pub memo: Option<String>,
    #[serde(default)]
    pub amount: Option<String>,
    #[serde(default)]
    pub account_path: Option<String>,
    #[serde(default)]
    pub category_path: Option<String>,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub is_transfer: bool,
    #[serde(default)]
    pub transfer_account_path: Option<String>,
    #[serde(default)]
    pub split_account_path: Option<String>,
    #[serde(default)]
    pub split_lines: u32,
    #[serde(default)]
    pub split_brief: Vec<SplitBrief>,
    #[serde(default)]
    pub needs_review: bool,
    #[serde(default)]
    pub schedule_id: Option<String>,
    #[serde(default)]
    pub schedule_pinned: bool,
    /// The schedule the row belongs to (its calendar icon, purser#1485).
    #[serde(default)]
    pub schedule: Option<crate::register::wire::ScheduleBrief>,
}

/// `GET /networth/potential` (`PotentialNetWorthOut`): the unvested-stock scenario.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
pub struct Potential {
    #[serde(default)]
    pub complete: bool,
    #[serde(default)]
    pub unvested_awards: u32,
    #[serde(default)]
    pub potential_net_worth: Option<String>,
    #[serde(default)]
    pub potential_assets: Option<String>,
    #[serde(default)]
    pub unvested_value: Option<String>,
    #[serde(default)]
    pub known_unvested_value: Option<String>,
    #[serde(default)]
    pub unknown_quantity_awards: u32,
    #[serde(default)]
    pub unpriced_symbols: Vec<String>,
    #[serde(default)]
    pub unsupported_currency_awards: u32,
    #[serde(default)]
    pub stale_price_symbols: Vec<String>,
    #[serde(default)]
    pub oldest_price_as_of: Option<String>,
    #[serde(default)]
    pub next_vest_date: Option<String>,
}

/// One item of `GET /budgets` (`BudgetOut`).
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct Budget {
    pub id: String,
    #[serde(default)]
    pub is_active: bool,
}

/// `GET /budgets/{id}/status` (`BudgetStatusOut`), its expense totals.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct BudgetStatus {
    pub totals: BudgetTotals,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct BudgetTotals {
    pub expense: ExpenseTotals,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct ExpenseTotals {
    pub actual: String,
    pub budget: String,
    /// Budget less actual: negative is over.
    pub variance: String,
}

/// One item of `GET /schedules` (`ScheduleOut`): whether its amount is an estimate.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct Schedule {
    pub id: String,
    #[serde(default)]
    pub amount_type: String,
}

/// `GET /schedules/{id}` (`ScheduleDetail`): its live occurrences, to name the one a Coming up
/// row is (an overridden due date can move an occurrence away from its rule's slot).
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
pub struct ScheduleDetail {
    #[serde(default)]
    pub instances: Vec<Occurrence>,
}

/// One occurrence (`InstanceOut`): its expected row and the rule's slot it fills.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct Occurrence {
    pub transaction_id: String,
    pub date: String,
    #[serde(default)]
    pub occurrence_date: Option<String>,
}

/// An account or a category by path (`AccountOut`), for names.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct Named {
    #[serde(default)]
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub path: String,
    #[serde(rename = "type", default)]
    pub account_type: String,
    #[serde(default)]
    pub currency: String,
}
