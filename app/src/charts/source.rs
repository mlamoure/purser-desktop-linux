//! Where a chart's read comes from: the person's Purser server, or, without one, the synthetic
//! answers in `synthetic/` (the same files the desktop suite's stub serves while the suite's
//! server release predates the chart reads).

use super::model::Chart;
use super::read::{self, BalanceQuery, Day};
use crate::grant::Grant;
use crate::net::{NetError, NetResult};
use anyhow::Result;
use std::time::Duration;

/// One chart read to ask for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Request {
    Balance {
        account_id: String,
        query: BalanceQuery,
    },
    NetWorth {
        /// `None`: the server's default window.
        range: Option<String>,
    },
    Spending {
        start: Day,
        end: Day,
        limit: u32,
        accounts: Vec<(String, String)>,
        previous: Option<(Day, Day)>,
    },
    Budget {
        /// A budget id, or `active`.
        budget_id: String,
        period: Option<String>,
    },
}

impl Request {
    /// The Overview's "Spending this month": the month to `today` (the server's ledger day),
    /// against the same days of the month before, the five largest categories.
    pub fn spending_this_month(today: &Day) -> Request {
        let (ps, pe) = today.previous_month_to_date();
        Request::Spending {
            start: today.month_start(),
            end: today.clone(),
            limit: 5,
            accounts: vec![],
            previous: Some((ps, pe)),
        }
    }

    pub fn path(&self) -> String {
        match self {
            Request::Balance { account_id, query } => query.path(account_id),
            Request::NetWorth { range } => read::net_worth_path(range.as_deref()),
            Request::Spending {
                start,
                end,
                limit,
                previous,
                accounts,
            } => {
                let mut path =
                    read::spending_path(start, end, *limit, previous.as_ref().map(|(a, b)| (a, b)));
                if !accounts.is_empty() {
                    path.push('&');
                    path.push_str(
                        &url::form_urlencoded::Serializer::new(String::new())
                            .extend_pairs(accounts.iter().map(|(k, v)| (k, v)))
                            .finish(),
                    );
                }
                path
            }
            Request::Budget { budget_id, period } => {
                read::budget_path(budget_id, period.as_deref())
            }
        }
    }

    /// The same request with another history window (Balance, Net worth).
    pub fn with_history(&self, range: &str) -> Request {
        match self {
            Request::Balance { account_id, query } => Request::Balance {
                account_id: account_id.clone(),
                query: BalanceQuery {
                    history: Some(range.to_string()),
                    forecast: query.forecast,
                },
            },
            Request::NetWorth { .. } => Request::NetWorth {
                range: Some(range.to_string()),
            },
            r => r.clone(),
        }
    }

    /// The same Balance request with another forecast length (`None`: off). At least one of
    /// history and forecast stays asked.
    pub fn with_forecast(&self, days: Option<u32>) -> Request {
        match self {
            Request::Balance { account_id, query } => Request::Balance {
                account_id: account_id.clone(),
                query: BalanceQuery {
                    history: query
                        .history
                        .clone()
                        .or_else(|| days.is_none().then(|| "3m".to_string())),
                    forecast: days,
                },
            },
            r => r.clone(),
        }
    }

    pub fn forecast(&self) -> Option<u32> {
        match self {
            Request::Balance { query, .. } => query.forecast,
            _ => None,
        }
    }

    /// The synthetic answer (no server): fixed synthetic data, whatever the query asks.
    pub fn synthetic(&self) -> Chart {
        match self {
            Request::Balance { account_id, .. } => {
                let owed = account_id.contains("card") || account_id.contains("loan");
                Chart::Balance(parse(if owed {
                    SYNTHETIC_BALANCE_OWED
                } else if account_id.contains("brokerage") {
                    SYNTHETIC_BALANCE_BROKERAGE
                } else {
                    SYNTHETIC_BALANCE
                }))
            }
            Request::NetWorth { .. } => Chart::NetWorth(parse(SYNTHETIC_NET_WORTH)),
            Request::Spending { .. } => Chart::Spending(parse(SYNTHETIC_SPENDING)),
            Request::Budget { .. } => Chart::Budget(parse(SYNTHETIC_BUDGET)),
        }
    }

    /// Parse a read's JSON body as this request's chart.
    pub fn parse(&self, body: &str) -> Result<Chart> {
        Ok(match self {
            Request::Balance { .. } => Chart::Balance(serde_json::from_str(body)?),
            Request::NetWorth { .. } => Chart::NetWorth(serde_json::from_str(body)?),
            Request::Spending { .. } => Chart::Spending(serde_json::from_str(body)?),
            Request::Budget { .. } => Chart::Budget(serde_json::from_str(body)?),
        })
    }
}

pub const SYNTHETIC_BALANCE: &str = include_str!("synthetic/balance.json");
pub const SYNTHETIC_BALANCE_OWED: &str = include_str!("synthetic/balance-card.json");
/// A brokerage account's year, with its "Starting value plus money added" (#1344).
pub const SYNTHETIC_BALANCE_BROKERAGE: &str = include_str!("synthetic/balance-brokerage.json");
pub const SYNTHETIC_NET_WORTH: &str = include_str!("synthetic/net-worth.json");
pub const SYNTHETIC_SPENDING: &str = include_str!("synthetic/spending.json");
pub const SYNTHETIC_BUDGET: &str = include_str!("synthetic/budget.json");

fn parse<T: serde::de::DeserializeOwned>(body: &str) -> T {
    serde_json::from_str(body).expect("the synthetic chart reads parse (tested)")
}

/// How long the app waits out a forecast that is updating (503 `forecast_updating`) before it
/// says so: the server asks for 2 seconds at a time while bank matching settles.
const FORECAST_WAIT: Duration = Duration::from_secs(30);

/// Ask the server for `request`'s read, through the sign-in's grant (which refreshes the access
/// token once on a 401). A forecast that is updating (503, `forecast_updating`, the one 503 the
/// balance chart read declares) is asked again every 2 seconds, as the server's `Retry-After`
/// says and the web app does.
pub async fn fetch(grant: &Grant, request: &Request) -> NetResult<Chart> {
    let path = request.path();
    let started = std::time::Instant::now();
    loop {
        match grant.get_json::<serde_json::Value>(&path).await {
            Ok(body) => {
                return request
                    .parse(&body.to_string())
                    .map_err(|e| NetError::Other(format!("GET {path}: {e}")));
            }
            Err(NetError::Status(503, _))
                if request.forecast().is_some() && started.elapsed() < FORECAST_WAIT =>
            {
                tokio::time::sleep(Duration::from_secs(2)).await;
            }
            Err(e) => return Err(e),
        }
    }
}
