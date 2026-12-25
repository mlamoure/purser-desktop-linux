//! What the shell shows about the session: the server and the signed-in user (for the status
//! line), the accounts grouped as the web sidebar groups them, and the Needs attention count.
//! Filled from the server's reads (`GET /accounts?include_balances=true`,
//! `GET /attention/summary`, `GET /auth/me`) or, in development, from synthetic data.

use crate::money::Amount;
use rust_decimal::Decimal;
use serde::Deserialize;
use std::str::FromStr as _;

/// One account as the sidebar shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccountSummary {
    pub id: String,
    pub name: String,
    /// The server's account type (`checking`, `credit_card`, …).
    pub account_type: String,
    /// The balance as the server sent it, a decimal string.
    pub balance: Option<String>,
    pub currency: String,
    /// A brokerage account's group (`brokerage`, `retirement`, `other`): the sidebar's
    /// sub-headings under Investments (server #1343).
    pub investment_group: Option<String>,
    /// One of the household's favorites (server #1580): first in its group in the sidebar.
    pub favorite: bool,
}

impl AccountSummary {
    pub fn balance_display(&self) -> Option<String> {
        self.balance
            .as_deref()
            .and_then(Amount::parse)
            .map(|a| a.display())
    }

    pub fn is_negative(&self) -> bool {
        self.balance
            .as_deref()
            .and_then(Amount::parse)
            .is_some_and(|a| a.is_negative())
    }
}

/// One item of `GET /accounts` (`AccountOut`), the fields the shell uses.
#[derive(Clone, Debug, Deserialize)]
pub struct ApiAccount {
    pub id: String,
    pub name: String,
    #[serde(rename = "type")]
    pub account_type: String,
    #[serde(default)]
    pub balance: Option<String>,
    #[serde(default = "usd")]
    pub currency: String,
    #[serde(default)]
    pub hidden_at: Option<String>,
    #[serde(default)]
    pub closed_at: Option<String>,
    /// The ledger path (`assets.checking`), the Accounts list's second line.
    #[serde(default)]
    pub path: String,
    /// A hand-valued asset's kind (`car`, `house`, …), on `property` accounts.
    #[serde(default)]
    pub asset: Option<ApiAsset>,
    /// A brokerage account's group, `brokerage`, `retirement` or `other` (server #1343,
    /// decision 336); `None` on other accounts.
    #[serde(default)]
    pub investment_group: Option<String>,
    /// When the household made it a favorite (server #1580); `None` when it is not one, and from
    /// a server that does not have favorites.
    #[serde(default)]
    pub favorite_at: Option<String>,
}

/// `AccountOut.asset`, the field the Accounts list uses.
#[derive(Clone, Debug, Default, Deserialize)]
pub struct ApiAsset {
    #[serde(default)]
    pub kind: Option<String>,
}

fn usd() -> String {
    "USD".into()
}

impl ApiAccount {
    /// Hidden and closed accounts are left out, as on the web.
    pub fn into_summary(self) -> Option<AccountSummary> {
        if self.hidden_at.is_some() || self.closed_at.is_some() {
            return None;
        }
        Some(AccountSummary {
            id: self.id,
            name: self.name,
            account_type: self.account_type,
            balance: self.balance,
            currency: self.currency,
            investment_group: self.investment_group,
            favorite: self.favorite_at.is_some(),
        })
    }
}

/// The web app's account groups (frontend `ACCOUNT_GROUPS`), in their order, then "Other".
pub const GROUPS: &[(&str, &str, &[&str])] = &[
    ("banking", "Banking", &["checking", "savings", "cash"]),
    ("credit_cards", "Credit cards", &["credit_card"]),
    ("investments", "Investments", &["brokerage"]),
    ("property", "Property", &["property"]),
    ("loans", "Loans", &["loan"]),
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccountGroup {
    pub key: &'static str,
    pub label: &'static str,
    /// The members, in the API's order; Investments' follow its sub-groups' order.
    pub accounts: Vec<AccountSummary>,
    /// The sum of the members' balances as a decimal string; `None` when the group mixes
    /// currencies (the web shows "Mixed currencies" then).
    pub subtotal: Option<String>,
    /// Investments only, when its accounts span more than one group: Brokerage, Retirement,
    /// Other, each with its subtotal (the web sidebar's sub-headings, #1343). Empty otherwise.
    pub subgroups: Vec<AccountSubgroup>,
}

/// Investment accounts under one of their groups.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccountSubgroup {
    pub key: &'static str,
    pub label: &'static str,
    pub accounts: Vec<AccountSummary>,
    pub subtotal: Option<String>,
}

fn subtotal_words(subtotal: Option<&str>) -> String {
    match subtotal.and_then(Amount::parse) {
        Some(a) => a.display(),
        None => "Mixed currencies".into(),
    }
}

impl AccountGroup {
    pub fn subtotal_display(&self) -> String {
        subtotal_words(self.subtotal.as_deref())
    }

    /// Whether the subtotal is below zero (a mixed-currency group's is not).
    pub fn is_negative(&self) -> bool {
        self.subtotal
            .as_deref()
            .and_then(Amount::parse)
            .is_some_and(|a| a.is_negative())
    }
}

impl AccountSubgroup {
    pub fn subtotal_display(&self) -> String {
        subtotal_words(self.subtotal.as_deref())
    }
}

/// The group an account type belongs to.
pub fn group_of(account_type: &str) -> (&'static str, &'static str) {
    GROUPS
        .iter()
        .find(|(_, _, types)| types.contains(&account_type))
        .map(|(k, l, _)| (*k, *l))
        .unwrap_or(("other", "Other"))
}

/// Group accounts as the web sidebar does, with the Accounts list's grouping
/// ([`crate::accounts::group_rows`]): empty groups are left out, subtotals are exact decimal sums
/// (never floats), a balance the server did not send counts as zero, and Investments has its
/// sub-groups when its accounts span more than one. Inside a group the accounts keep the server's
/// order, which the palette lists them in; the sidebar puts the favorites first as it draws them
/// ([`crate::accounts::favorites_first`]).
pub fn group_accounts(accounts: &[AccountSummary]) -> Vec<AccountGroup> {
    use crate::accounts::{AccountRow, group_rows};
    let rows: Vec<AccountRow> = accounts.iter().map(AccountRow::from).collect();
    let by_id: std::collections::HashMap<&str, &AccountSummary> =
        accounts.iter().map(|a| (a.id.as_str(), a)).collect();
    let back = |rows: &[AccountRow]| -> Vec<AccountSummary> {
        rows.iter()
            .filter_map(|r| by_id.get(r.id.as_str()).map(|a| (*a).clone()))
            .collect()
    };
    group_rows(&rows)
        .into_iter()
        .map(|g| AccountGroup {
            key: g.key,
            label: g.label,
            accounts: back(&g.rows),
            subtotal: g.subtotal.amount,
            subgroups: g
                .subgroups
                .iter()
                .map(|s| AccountSubgroup {
                    key: s.key,
                    label: s.label,
                    accounts: back(&s.rows),
                    subtotal: s.subtotal.amount.clone(),
                })
                .collect(),
        })
        .collect()
}

/// The exact sum of decimal strings, or `None` if one does not parse.
pub fn sum_decimal<'a>(values: impl IntoIterator<Item = &'a str>) -> Option<String> {
    let mut total = Decimal::ZERO;
    for v in values {
        total = total.checked_add(Decimal::from_str(v.trim()).ok()?)?;
    }
    Some(total.normalize().to_string())
}

/// How the app stands with its server, for the status line (the Connect screen's step is
/// [`crate::connect::Step`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Connection {
    /// No paired server yet.
    NotConnected(String),
    /// A paired server, not signed in.
    Ready,
    Busy(&'static str),
    SignedIn,
    Failed(String),
    /// The pinned CA was not in the server's chain: re-pair.
    IdentityChanged,
    /// Synthetic data, no server.
    Synthetic,
}

/// How the server's certificate is trusted, for the status line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trust {
    PinnedCa,
    System,
}

/// Everything the shell's chrome shows about the session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Session {
    /// The server's host (and port when not 443).
    pub server: Option<String>,
    pub trust: Option<Trust>,
    pub user: Option<String>,
    pub connection: Connection,
    pub groups: Vec<AccountGroup>,
    pub accounts_loaded: bool,
    /// Needs attention's `counted`; `None` before it loads.
    pub attention: Option<u32>,
    /// The sign-in is kept in memory only (no keyring answered).
    pub memory_only: bool,
}

impl Default for Session {
    fn default() -> Self {
        Session {
            server: None,
            trust: None,
            user: None,
            connection: Connection::NotConnected("no server".into()),
            groups: Vec::new(),
            accounts_loaded: false,
            attention: None,
            memory_only: false,
        }
    }
}

impl Session {
    pub fn account(&self, id: &str) -> Option<&AccountSummary> {
        self.groups
            .iter()
            .flat_map(|g| &g.accounts)
            .find(|a| a.id == id)
    }

    pub fn account_named(&self, name: &str) -> Option<&AccountSummary> {
        self.groups
            .iter()
            .flat_map(|g| &g.accounts)
            .find(|a| a.name == name)
    }

    pub fn all_accounts(&self) -> impl Iterator<Item = &AccountSummary> {
        self.groups.iter().flat_map(|g| &g.accounts)
    }

    /// Words for a screen reader after the Needs attention link: ", 3 items".
    pub fn attention_words(&self) -> Option<String> {
        match self.attention {
            Some(0) | None => None,
            Some(1) => Some("1 item".into()),
            Some(n) => Some(format!("{n} items")),
        }
    }
}

/// Synthetic accounts for running without a server (development and in-process tests): the
/// sidebar's, without the hidden and closed ones.
pub fn synthetic_accounts() -> Vec<AccountSummary> {
    synthetic_api_accounts()
        .into_iter()
        .filter_map(ApiAccount::into_summary)
        .collect()
}

/// Every synthetic account as `GET /accounts?include_hidden=true&include_closed=true` would
/// answer: two investment groups, a hidden and a closed account (the Accounts list, issue #12).
pub fn synthetic_api_accounts() -> Vec<ApiAccount> {
    let a = |id: &str, name: &str, t: &str, path: &str, bal: &str| ApiAccount {
        id: id.into(),
        name: name.into(),
        account_type: t.into(),
        balance: Some(bal.into()),
        currency: "USD".into(),
        hidden_at: None,
        closed_at: None,
        path: path.into(),
        asset: None,
        investment_group: (t == "brokerage").then(|| "brokerage".into()),
        favorite_at: None,
    };
    vec![
        a(
            "syn-checking",
            "Everyday Checking",
            "checking",
            "assets.checking",
            "4210.5500",
        ),
        a(
            "syn-savings",
            "Rainy Day Savings",
            "savings",
            "assets.savings",
            "12500.00",
        ),
        ApiAccount {
            hidden_at: Some("2026-10-01T00:00:00Z".into()),
            ..a("syn-wallet", "Old Wallet", "cash", "assets.wallet", "12.00")
        },
        ApiAccount {
            closed_at: Some("2026-09-01T00:00:00Z".into()),
            ..a(
                "syn-closed",
                "Closed Savings",
                "savings",
                "assets.closed_savings",
                "0.25",
            )
        },
        a(
            "syn-card",
            "Northwind Rewards Card",
            "credit_card",
            "liabilities.northwind_card",
            "-845.12",
        ),
        a(
            "syn-brokerage",
            "Contoso Brokerage",
            "brokerage",
            "assets.contoso_brokerage",
            "38021.40",
        ),
        ApiAccount {
            investment_group: Some("retirement".into()),
            ..a(
                "syn-ira",
                "Fabrikam Roth IRA",
                "brokerage",
                "assets.fabrikam_ira",
                "61250.75",
            )
        },
        ApiAccount {
            asset: Some(ApiAsset {
                kind: Some("car".into()),
            }),
            ..a(
                "syn-car",
                "Family Car",
                "property",
                "assets.car",
                "18000.00",
            )
        },
    ]
}
