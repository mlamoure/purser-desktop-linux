//! The Overview (issue #9), without a window: its reads ([`Read`]), what it says ([`words`]),
//! the server's answers ([`wire`]) and synthetic answers for `PURSER_SYNTHETIC=1` and the
//! in-process walkthroughs ([`synthetic`]). `pages/overview.rs` is the GPUI view.
//!
//! The web page is the reference (server main, `pages/Dashboard.tsx` and `pages/overview/`):
//! the same reads, in the same words. The charts' figures come from the chart reads through the
//! chart kit; the Needs attention card is the Needs attention page's model in its preview form.

pub mod checklist;
pub mod synthetic;
pub mod wire;
pub mod words;

use crate::grant::Grant;
use crate::net::NetError;
use serde_json::Value;
use std::sync::Arc;

/// One read the Overview makes (each a REST GET; the list reads are also live subscriptions).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Read {
    /// Every connection, for the bank feed line and Sync now.
    Connections,
    /// The unvested-stock scenario under Net worth.
    Potential,
    /// The budgets (the budget line needs exactly one active).
    Budgets,
    /// The one active budget's status.
    BudgetStatus(String),
    /// The schedules, to mark an estimated amount in Coming up.
    Schedules,
    /// The visible accounts (the checking accounts Coming up names a forecast line for).
    Accounts,
    /// Every account, hidden and closed too, by path (names and register links).
    AllAccounts,
    /// The categories, by path (names).
    Categories,
    /// The next 30 days' expected rows from `today`, at `offset` (the soonest are the list's
    /// last rows: a second read at its end when they do not all fit).
    Expected { today: String, offset: u32 },
    /// The newest pending and posted rows.
    Recent,
    /// One schedule with its occurrences: which occurrence a Coming up row is, for the agent
    /// anchor's date (the web's `scheduleOccurrence`). REST only.
    Schedule(String),
}

impl Read {
    /// The GET path with its query.
    pub fn path(&self) -> String {
        match self {
            Read::Connections => "/connections".into(),
            Read::Potential => "/networth/potential".into(),
            Read::Budgets => "/budgets".into(),
            Read::BudgetStatus(id) => format!("/budgets/{}/status", encode(id)),
            Read::Schedules => "/schedules".into(),
            Read::Schedule(id) => format!("/schedules/{}", encode(id)),
            Read::Accounts => "/accounts?include_balances=true".into(),
            Read::AllAccounts => "/accounts?include_hidden=true&include_closed=true".into(),
            Read::Categories => "/categories".into(),
            Read::Expected { today, offset } => {
                let end = crate::attention::words::add_days(today, words::COMING_UP_DAYS);
                let mut p = format!(
                    "/transactions?status=expected&start={}&end={}&limit={}",
                    encode(today),
                    encode(&end),
                    words::SHOWN
                );
                if *offset > 0 {
                    p.push_str(&format!("&offset={offset}"));
                }
                p
            }
            Read::Recent => format!(
                "/transactions?status=pending&status=posted&limit={}",
                words::SHOWN
            ),
        }
    }

    /// The subscription's name on the live socket (readable, made unique by the hub).
    pub fn live_name(&self) -> &'static str {
        match self {
            Read::Connections => "overview-connections",
            Read::Potential => "overview-potential",
            Read::Budgets => "overview-budgets",
            Read::BudgetStatus(_) => "overview-budget",
            Read::Schedules => "overview-schedules",
            Read::Schedule(_) => "overview-schedule",
            Read::Accounts => "overview-accounts",
            Read::AllAccounts => "overview-names",
            Read::Categories => "overview-categories",
            Read::Expected { .. } => "overview-expected",
            Read::Recent => "overview-recent",
        }
    }
}

fn encode(s: &str) -> String {
    url::form_urlencoded::byte_serialize(s.as_bytes()).collect()
}

/// Where the Overview's reads go: the person's server through the grant, or the synthetic
/// answers.
#[derive(Clone)]
pub enum Source {
    Server(Arc<Grant>),
    Synthetic,
}

impl Source {
    pub async fn read(&self, path: String) -> Result<Value, NetError> {
        match self {
            Source::Server(grant) => grant.get_json::<Value>(&path).await,
            Source::Synthetic => synthetic::answer(&path)
                .ok_or_else(|| NetError::Status(404, format!("{path}: no synthetic answer"))),
        }
    }
}
