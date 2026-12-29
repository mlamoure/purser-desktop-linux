//! The server's chart reads (purser #1333, its DESIGN.md "Chart reads"), as the app receives them.
//!
//! Every figure a chart shows is a field here: points, markers, alerts, tiles and footnote facts.
//! Money stays a decimal string ([`Money`]), validated on arrival; it becomes a
//! [`rust_decimal::Decimal`] only for the plot's scale (a pixel position), never a float. An unknown `kind`
//! from a newer server reads as `Other` and is not drawn, rather than failing the read.

use crate::money::Amount;
use rust_decimal::Decimal;
use serde::{Deserialize, Deserializer};
use std::str::FromStr as _;

/// A decimal string as the API sends it (`"-83.1200"`), validated on arrival.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Money(String);

impl Money {
    pub fn parse(s: &str) -> Option<Self> {
        Amount::parse(s)?;
        Decimal::from_str(s.trim()).ok()?;
        Some(Money(s.trim().to_string()))
    }

    /// The string exactly as the server sent it.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn amount(&self) -> Amount {
        Amount::parse(&self.0).expect("validated on arrival")
    }

    /// The exact value, for the plot's scale only.
    pub fn decimal(&self) -> Decimal {
        Decimal::from_str(&self.0).expect("validated on arrival")
    }

    /// `$1,234.57`, `-$45.10`.
    pub fn display(&self) -> String {
        self.amount().display()
    }

    pub fn is_negative(&self) -> bool {
        self.amount().is_negative()
    }
}

impl<'de> Deserialize<'de> for Money {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        Money::parse(&s).ok_or_else(|| serde::de::Error::custom(format!("not a decimal: {s:?}")))
    }
}

/// An ISO calendar day (`2026-12-13`), validated on arrival.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Day(String);

impl Day {
    pub fn parse(s: &str) -> Option<Self> {
        let s = s.get(..10)?;
        let (y, m, d) = ymd(s)?;
        if !(1..=12).contains(&m) || d == 0 || d > days_in_month(y, m) {
            return None;
        }
        Some(Day(s.to_string()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Days since 1970-01-01, so x positions follow the calendar where the sampled dates are
    /// not evenly spaced (geometry only).
    pub fn ordinal(&self) -> i64 {
        let (y, m, d) = ymd(&self.0).expect("validated on arrival");
        days_from_civil(y, m, d)
    }

    pub fn year(&self) -> i64 {
        ymd(&self.0).expect("validated").0
    }

    pub fn month(&self) -> u32 {
        ymd(&self.0).expect("validated").1
    }

    pub fn day(&self) -> u32 {
        ymd(&self.0).expect("validated").2
    }

    /// The first day of this day's month.
    pub fn month_start(&self) -> Day {
        Day(format!("{:04}-{:02}-01", self.year(), self.month()))
    }

    /// The same span of the month before: its first day to this day of the month, or its last
    /// day when it is shorter (Mar 31 -> Feb 1 to Feb 28).
    pub fn previous_month_to_date(&self) -> (Day, Day) {
        let (y, m) = if self.month() == 1 {
            (self.year() - 1, 12)
        } else {
            (self.year(), self.month() - 1)
        };
        let d = self.day().min(days_in_month(y, m));
        (
            Day(format!("{y:04}-{m:02}-01")),
            Day(format!("{y:04}-{m:02}-{d:02}")),
        )
    }
}

impl<'de> Deserialize<'de> for Day {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        Day::parse(&s).ok_or_else(|| serde::de::Error::custom(format!("not a date: {s:?}")))
    }
}

fn ymd(s: &str) -> Option<(i64, u32, u32)> {
    let mut it = s.splitn(3, '-');
    let y = it.next()?;
    let m = it.next()?;
    let d = it.next()?;
    if y.len() != 4 || m.len() != 2 || d.len() != 2 {
        return None;
    }
    Some((y.parse().ok()?, m.parse().ok()?, d.parse().ok()?))
}

fn days_in_month(y: i64, m: u32) -> u32 {
    match m {
        2 if (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// Howard Hinnant's `days_from_civil`.
fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let m = i64::from(m);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + i64::from(d) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct DateValue {
    pub date: Day,
    pub value: Money,
}

// ---------------------------------------------------------------------------------------------
// Account balance and forecast: GET /accounts/{id}/charts/balance
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Debug, Deserialize)]
pub struct BalanceChart {
    pub account_id: String,
    pub currency: String,
    /// A card or loan: every value is what is owed.
    pub owed: bool,
    pub today: Day,
    /// The history window answered (`3m`); `None`: no history asked.
    pub history: Option<String>,
    /// Days ahead answered; `None`: no forecast.
    pub forecast: Option<u32>,
    #[serde(default)]
    pub first_activity: Option<Day>,
    /// The history windows the account covers.
    #[serde(default)]
    pub ranges: Vec<String>,
    #[serde(default)]
    pub credit_limit: Option<Money>,
    pub points: Vec<BalancePoint>,
    #[serde(default)]
    pub markers: Vec<Marker>,
    #[serde(default)]
    pub alerts: Vec<Alert>,
    pub tiles: BalanceTiles,
    #[serde(default)]
    pub footnote: Option<Footnote>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct BalancePoint {
    pub date: Day,
    /// The plotted value (what is owed on a card or loan).
    pub value: Money,
    /// A forecast day (drawn dashed); false for history and Today.
    pub forecast: bool,
    /// A brokerage account's history and Today (#1344): the starting value plus money added,
    /// drawn as its own dashed line; `None` elsewhere.
    #[serde(default)]
    pub put_in: Option<Money>,
    /// Where `put_in` is given: the gain that day.
    #[serde(default)]
    pub gain: Option<Money>,
    #[serde(default)]
    pub low: Option<Money>,
    #[serde(default)]
    pub high: Option<Money>,
    #[serde(default)]
    pub scheduled: Option<u32>,
    #[serde(default)]
    pub events: Option<Vec<ForecastEvent>>,
}

/// One occurrence on a forecast day (purser decision 379, #1442): the same shape as
/// `GET /forecast`'s `days[].events[]`.
#[derive(Clone, Debug, Deserialize)]
pub struct ForecastEvent {
    #[serde(default)]
    pub certainty: Option<crate::bills::api::Certainty>,
    #[serde(default)]
    pub basis: Option<String>,
    /// The row's description.
    pub label: String,
    /// The account's leg in the ledger's sign, as its register shows it.
    pub amount: Money,
    #[serde(default)]
    pub overdue: bool,
    /// Missing under `withhold=amount` along with `amount`'s band (#1446): no band.
    #[serde(default)]
    pub range: Option<EventRange>,
    /// The payee's name; `None` on a transfer (named by `label`) and from a server before
    /// decision 379.
    #[serde(default)]
    pub payee: Option<String>,
    /// The instance or one-off expected row; `None` on a projected slot.
    #[serde(default)]
    pub transaction_id: Option<String>,
    /// The schedule and the rule slot it fills; both `None` on a one-off row.
    #[serde(default)]
    pub schedule_id: Option<String>,
    #[serde(default)]
    pub occurrence_date: Option<Day>,
}

impl ForecastEvent {
    /// What a day card names the occurrence by: its payee, as the register does, or its
    /// description where it has none (a transfer).
    pub fn name(&self) -> &str {
        self.payee.as_deref().unwrap_or(&self.label)
    }

    /// The description under the name when it says something else, so two schedules from one
    /// payee on one day are told apart.
    pub fn detail(&self) -> Option<&str> {
        self.payee
            .as_deref()
            .filter(|p| *p != self.label)
            .map(|_| self.label.as_str())
    }
}

#[derive(Clone, Debug, Deserialize)]
pub struct EventRange {
    pub low: Money,
    pub high: Money,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum MarkerKind {
    Lowest,
    MostOwed,
    Today,
    MinimumBalance,
    Scheduled,
    #[serde(other)]
    Other,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Marker {
    pub kind: MarkerKind,
    #[serde(default)]
    pub date: Option<Day>,
    #[serde(default)]
    pub value: Option<Money>,
    #[serde(default)]
    pub index: Option<usize>,
    #[serde(default)]
    pub forecast: Option<bool>,
    #[serde(default)]
    pub count: Option<u32>,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AlertKind {
    BelowZero,
    BelowMinimum,
    OverLimit,
    #[serde(other)]
    Other,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Alert {
    pub kind: AlertKind,
    pub date: Day,
    pub value: Money,
    #[serde(default)]
    pub threshold: Option<Money>,
    /// Today's opening balance is already past the line ("is below zero now").
    pub opening: bool,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Lowest {
    pub date: Day,
    pub value: Money,
    pub forecast: bool,
    #[serde(default)]
    pub below_minimum: Option<Money>,
    #[serde(default)]
    pub over_limit: Option<Money>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct BalanceTiles {
    pub change: Option<Money>,
    /// A percent as a decimal string (`"18.72"`); null at a zero opening or from 1,000%.
    pub change_pct: Option<Money>,
    pub opening: Option<DateValue>,
    pub current: Option<Money>,
    pub lowest: Option<Lowest>,
    pub at_end: Option<DateValue>,
    /// A brokerage account: the gain over the window, today's value less the starting value
    /// plus money added (#1344).
    #[serde(default)]
    pub gain: Option<Money>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Footnote {
    pub scheduled_count: u32,
    pub flat: bool,
    pub banded: bool,
    pub suggestions_open: u32,
    /// Bills with a bank row waiting to be confirmed; not shown on the chart (L117).
    pub matches_pending: u32,
    #[serde(default)]
    pub could_dip: Option<DateValue>,
}

impl BalanceChart {
    pub fn marker(&self, kind: MarkerKind) -> Option<&Marker> {
        self.markers.iter().find(|m| m.kind == kind)
    }

    /// The plot's extreme: `lowest`, or `most_owed` on a card or loan.
    pub fn extreme(&self) -> Option<&Marker> {
        self.markers
            .iter()
            .find(|m| matches!(m.kind, MarkerKind::Lowest | MarkerKind::MostOwed))
    }

    pub fn minimum_balance(&self) -> Option<&Money> {
        self.marker(MarkerKind::MinimumBalance)
            .and_then(|m| m.value.as_ref())
    }

    /// Whether the chart draws a brokerage account's "Starting value plus money added" line:
    /// at least two days carry it, as on the web.
    pub fn has_put_in(&self) -> bool {
        self.points.iter().filter(|p| p.put_in.is_some()).count() > 1
    }

    pub fn today_index(&self) -> Option<usize> {
        self.marker(MarkerKind::Today).and_then(|m| m.index)
    }
}

// ---------------------------------------------------------------------------------------------
// Net worth: GET /charts/net-worth
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Debug, Deserialize)]
pub struct NetWorthChart {
    pub today: Day,
    pub range: String,
    #[serde(default)]
    pub ranges: Vec<String>,
    #[serde(default)]
    pub history_start: Option<Day>,
    pub start: Day,
    pub end: Day,
    pub points: Vec<DateValue>,
    pub tiles: NetWorthTiles,
}

#[derive(Clone, Debug, Deserialize)]
pub struct NetWorthTiles {
    pub net_worth: Money,
    pub assets: Money,
    /// Signed as net worth adds it: negative.
    pub liabilities: Money,
    pub change: Money,
    pub change_pct: Option<Money>,
}

// ---------------------------------------------------------------------------------------------
// Spending by category: GET /charts/spending
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Debug, Deserialize)]
pub struct SpendingChart {
    pub start: Day,
    pub end: Day,
    #[serde(default)]
    pub previous_start: Option<Day>,
    #[serde(default)]
    pub previous_end: Option<Day>,
    pub total: Money,
    pub group_count: u32,
    pub bars: Vec<SpendingBar>,
    #[serde(default)]
    pub everything_else: Option<SpendingRest>,
    pub tiles: SpendingTiles,
}

#[derive(Clone, Debug, Deserialize)]
pub struct SpendingBar {
    pub key: String,
    pub name: String,
    /// The category has sub-categories (Spending's "Where it went" opens it in place).
    #[serde(default)]
    pub has_children: bool,
    pub total: Money,
    pub share_pct: Option<u32>,
    pub transaction_count: u32,
    #[serde(default)]
    pub previous: Option<Money>,
    #[serde(default)]
    pub change: Option<Money>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct SpendingRest {
    pub total: Money,
    pub share_pct: Option<u32>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct SpendingTiles {
    pub spending: Money,
    pub income: Money,
    pub left_over: Money,
    pub left_over_pct: Option<i64>,
    #[serde(default)]
    pub previous: Option<SpendingPrevious>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct SpendingPrevious {
    pub spending: Money,
    pub income: Money,
    pub left_over: Money,
    pub spending_change: Money,
    pub income_change: Money,
    pub left_over_change: Money,
}

// ---------------------------------------------------------------------------------------------
// Budget against actual: GET /budgets/{id}/charts/actual
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Debug, Deserialize)]
pub struct BudgetChart {
    pub budget_id: String,
    pub view: String,
    #[serde(default)]
    pub period: Option<String>,
    pub start: Day,
    pub end: Day,
    pub paced: bool,
    pub groups: Vec<BudgetGroup>,
    pub counts: BudgetCounts,
    pub legend: BudgetLegend,
}

#[derive(Clone, Debug, Deserialize)]
pub struct BudgetGroup {
    pub kind: String,
    pub label: String,
    pub bars: Vec<BudgetBar>,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum BudgetState {
    OnTrack,
    Over,
    ProjectedOver,
    AbovePlan,
    #[serde(other)]
    Other,
}

#[derive(Clone, Debug, Deserialize)]
pub struct BudgetBar {
    pub category: String,
    pub name: String,
    pub kind: String,
    pub budget: Money,
    pub actual: Money,
    pub variance: Money,
    #[serde(default)]
    pub scheduled_remaining: Option<Money>,
    #[serde(default)]
    pub expected_to_date: Option<Money>,
    pub state: BudgetState,
}

#[derive(Clone, Debug, Deserialize)]
pub struct BudgetCounts {
    pub bars: u32,
    pub over: u32,
    pub projected_over: u32,
}

#[derive(Clone, Debug, Deserialize)]
pub struct BudgetLegend {
    pub scheduled: bool,
    pub paced: bool,
}

// ---------------------------------------------------------------------------------------------
// Queries
// ---------------------------------------------------------------------------------------------

/// The history windows, shortest first, as the server names them (`ChartRange`).
pub const HISTORY_RANGES: [&str; 8] = ["1m", "3m", "6m", "ytd", "1y", "5y", "10y", "all"];

/// The forecast lengths the Balance card offers, in days (`None`: off).
pub const FORECAST_RANGES: [Option<u32>; 4] = [None, Some(30), Some(90), Some(365)];

/// `GET /accounts/{id}/charts/balance?history=…&forecast=…`. At least one of the two is asked
/// (the server refuses neither).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BalanceQuery {
    /// A window from [`HISTORY_RANGES`], or `None` for the forecast alone (`history=off`).
    pub history: Option<String>,
    pub forecast: Option<u32>,
}

impl BalanceQuery {
    pub fn path(&self, account_id: &str) -> String {
        let history = self.history.as_deref().unwrap_or("off");
        let mut p = format!(
            "/accounts/{}/charts/balance?history={}",
            encode(account_id),
            encode(history)
        );
        if let Some(days) = self.forecast {
            p.push_str(&format!("&forecast={days}"));
        }
        p
    }

    /// Whether an account of this type opens with a forecast.
    pub fn cash_flow(account_type: &str) -> bool {
        matches!(
            account_type,
            "checking" | "savings" | "cash" | "credit_card"
        )
    }

    /// Where the Balance card opens for an account type (the web app's `chartDefaults`):
    /// cash-flow accounts and credit cards at 3 months back and 30 days ahead, any other type
    /// at a year with the forecast off; a closed account never forecasts.
    pub fn default_for(account_type: &str, closed: bool) -> Self {
        let cash_flow = Self::cash_flow(account_type);
        BalanceQuery {
            history: Some(if cash_flow { "3m" } else { "1y" }.to_string()),
            forecast: (cash_flow && !closed).then_some(30),
        }
    }
}

/// `GET /charts/net-worth?range=…` (`None`: the server's default).
pub fn net_worth_path(range: Option<&str>) -> String {
    match range {
        Some(r) => format!("/charts/net-worth?range={}", encode(r)),
        None => "/charts/net-worth".to_string(),
    }
}

/// `GET /charts/spending?start&end&limit[&previous_start&previous_end]`.
pub fn spending_path(start: &Day, end: &Day, limit: u32, previous: Option<(&Day, &Day)>) -> String {
    let mut p = format!(
        "/charts/spending?start={}&end={}&limit={limit}",
        start.as_str(),
        end.as_str()
    );
    if let Some((ps, pe)) = previous {
        p.push_str(&format!(
            "&previous_start={}&previous_end={}",
            ps.as_str(),
            pe.as_str()
        ));
    }
    p
}

/// `GET /budgets/{id}/charts/actual[?period=…]` (`id` may be `active`).
pub fn budget_path(budget_id: &str, period: Option<&str>) -> String {
    let mut p = format!("/budgets/{}/charts/actual", encode(budget_id));
    if let Some(period) = period {
        p.push_str(&format!("?period={}", encode(period)));
    }
    p
}

fn encode(s: &str) -> String {
    url::form_urlencoded::byte_serialize(s.as_bytes()).collect()
}
