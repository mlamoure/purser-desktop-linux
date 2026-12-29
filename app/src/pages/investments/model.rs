//! Query and write contracts for the investment views. Amounts arrive as decimal strings.
//! Only the server computes totals, rates, drift, tax terms and sale estimates.
use crate::nav::Route;
use serde_json::{Value, json};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Tab {
    #[default]
    Holdings,
    Performance,
    Allocation,
    History,
    Tax,
    Sales,
    Unsold,
    Losses,
    Positions,
    Realized,
    Vesting,
}
impl Tab {
    pub fn label(self) -> &'static str {
        match self {
            Self::Holdings => "Holdings",
            Self::Performance => "Performance",
            Self::Allocation => "Allocation",
            Self::History => "Mix over time",
            Self::Tax => "Tax",
            Self::Sales => "Sold",
            Self::Unsold => "Not sold",
            Self::Losses => "Losses",
            Self::Positions => "Positions",
            Self::Realized => "Realized gains",
            Self::Vesting => "Vesting",
        }
    }
}
#[derive(Debug, Clone, Default)]
pub(super) struct View {
    pub tab: Tab,
    pub group: String,
    pub grouping: String,
    pub period: String,
    pub start: String,
    pub end: String,
    pub benchmark: String,
    pub year: String,
    pub cursor: Vec<String>,
    pub position: String,
    pub lots: bool,
}
pub(super) type Pairs = Vec<(String, String)>;
pub(super) fn account(route: &Route) -> Option<&str> {
    match route {
        Route::Holding { account_id, .. } | Route::AccountHoldings { account_id } => {
            Some(account_id)
        }
        _ => None,
    }
}
pub(super) fn symbol(route: &Route) -> Option<&str> {
    if let Route::Holding { symbol, .. } = route {
        Some(symbol)
    } else {
        None
    }
}
pub(super) fn segment(id: &str) -> String {
    url::form_urlencoded::byte_serialize(id.as_bytes())
        .collect::<String>()
        .replace('+', "%20")
}
impl View {
    pub fn query(&self, route: &Route) -> (String, Pairs) {
        let mut params = Vec::new();
        let mut put = |k: &str, v: &str| {
            if !v.is_empty() {
                params.push((k.to_owned(), v.to_owned()));
            }
        };
        if self.tab == Tab::Realized {
            put("year", &self.year);
            if let Some(s) = symbol(route) {
                put("symbol", s)
            }
            return (
                format!(
                    "/accounts/{}/realized-gains",
                    segment(account(route).unwrap_or_default())
                ),
                params,
            );
        }
        if self.tab == Tab::Positions {
            // Closed positions too, so Reopen… stays in reach (L95, L66).
            put("include_closed", "true");
            if let Some(s) = symbol(route) {
                put("symbol", s);
            }
            return (
                format!(
                    "/accounts/{}/positions",
                    segment(account(route).unwrap_or_default())
                ),
                params,
            );
        }
        if self.tab == Tab::Vesting {
            put("include_vests", "true");
            // An award that has fully vested is still listed, as the web asks (I2).
            put("include_zero", "true");
            if let Some(s) = symbol(route) {
                put("symbol", s);
            }
            return (
                format!(
                    "/accounts/{}/awards",
                    segment(account(route).unwrap_or_default())
                ),
                params,
            );
        }
        if let Some(a) = account(route) {
            put("account", a)
        } else {
            put("group", &self.group)
        }
        if matches!(self.tab, Tab::Performance | Tab::History) {
            if self.start.is_empty() {
                put("period", &self.period)
            } else {
                put("start", &self.start)
            }
            put("end", &self.end);
        }
        let path = match self.tab {
            Tab::Holdings => {
                put("group_by", &self.grouping);
                put("period", &self.period);
                put("as_of", &self.end);
                put(
                    "benchmark",
                    self.benchmark.split(',').next().unwrap_or_default().trim(),
                );
                "/holdings/portfolio"
            }
            Tab::Performance => {
                if let Some(s) = symbol(route) {
                    put("symbol", s)
                } else {
                    put("breakdown", &self.grouping)
                }
                for b in self.benchmark.split(',').take(2) {
                    put("benchmark", b.trim())
                }
                put("chart", "true");
                "/investments/performance"
            }
            Tab::Allocation => {
                put("as_of", &self.end);
                "/investments/allocation"
            }
            Tab::History => "/investments/allocation/history",
            Tab::Tax | Tab::Sales => {
                put("year", &self.year);
                if self.tab == Tab::Sales {
                    "/investments/tax/sales"
                } else {
                    "/investments/tax"
                }
            }
            Tab::Unsold | Tab::Losses => {
                put(
                    "view",
                    if self.tab == Tab::Losses {
                        "losses"
                    } else if self.lots {
                        "lot"
                    } else {
                        "holding"
                    },
                );
                "/investments/tax/unsold"
            }
            _ => unreachable!(),
        };
        if let Some(c) = self.cursor.last() {
            put("cursor", c)
        }
        (path.to_string(), params)
    }
}
pub(super) const CLASSES: [&str; 8] = [
    "us_stocks",
    "international_stocks",
    "bonds",
    "cash",
    "real_estate",
    "commodities",
    "crypto",
    "other",
];
/// The holdings table's columns, as the web's `CATALOG` (`lib/holdingColumns.tsx`): the key is
/// the portfolio line's field (a saved set names these), the title the web's header.
pub(super) const COLUMNS: [(&str, &str); 16] = [
    ("quantity", "Shares"),
    ("price", "Price"),
    ("price_as_of", "Price date"),
    ("market_value", "Value"),
    ("cost_basis", "Cost basis"),
    ("unrealized_gain", "Total gain"),
    ("gain_pct", "Total gain %"),
    ("weight_pct", "Weight"),
    ("short_term_gain", "Short-term"),
    ("long_term_gain", "Long-term"),
    ("open_lots", "Lots"),
    ("added", "You added"),
    ("period_gain", "Gain"),
    ("paid_out", "Dividends paid"),
    ("return", "Your return"),
    ("vs_benchmark_points", "vs benchmark"),
];
/// A column's header, "" for a key that is not a column.
pub(super) fn column_title(key: &str) -> &'static str {
    COLUMNS
        .iter()
        .find(|(k, _)| *k == key)
        .map_or("", |(_, t)| t)
}
/// The columns that need the portfolio read with a period (the web's `period: true`).
pub(super) fn period_column(key: &str) -> bool {
    matches!(
        key,
        "added" | "period_gain" | "paid_out" | "return" | "vs_benchmark_points"
    )
}
/// A set has two to eight columns (the web's `MIN_COLUMNS`, `MAX_COLUMNS`).
pub(super) const SET_SIZE: std::ops::RangeInclusive<usize> = 2..=8;
pub(super) type Columns = BTreeMap<String, Vec<String>>;
/// The built-in sets, in the web's order.
pub(super) const PRESETS: [&str; 3] = ["Simple", "Performance", "Tax"];
pub(super) fn preset_columns() -> Columns {
    [
        (
            "Simple",
            &[
                "quantity",
                "price",
                "market_value",
                "unrealized_gain",
                "weight_pct",
            ][..],
        ),
        (
            "Performance",
            &[
                "market_value",
                "added",
                "period_gain",
                "return",
                "vs_benchmark_points",
            ][..],
        ),
        (
            "Tax",
            &[
                "quantity",
                "cost_basis",
                "market_value",
                "short_term_gain",
                "long_term_gain",
            ][..],
        ),
    ]
    .into_iter()
    .map(|(name, cols)| {
        (
            name.to_owned(),
            cols.iter().map(|s| s.to_string()).collect(),
        )
    })
    .collect()
}
#[derive(Clone, Debug)]
pub(super) enum Form {
    Position(super::positions::Change),
    Range,
    Year,
    Columns,
    Price(String),
    Target,
    Classify(String),
    Estimate(String),
    Import,
    Plan(String),
}
impl Form {
    pub fn title(&self) -> &'static str {
        match self {
            Self::Position(change) => change.title(),
            Self::Range => "Dates and benchmarks",
            Self::Year => "Tax year",
            Self::Columns => "Save column set",
            Self::Price(_) => "Record price",
            Self::Target => "Target mix",
            Self::Classify(_) => "Classify",
            Self::Estimate(_) => "What if I sell?",
            Self::Import => "Import lots",
            Self::Plan(_) => "Edit plan name",
        }
    }
    pub fn fields(&self) -> Vec<&'static str> {
        match self {
            Self::Position(change) => change.fields().into_iter().map(|f| f.label).collect(),
            Self::Range => vec!["Start date", "End date", "Benchmarks"],
            Self::Year => vec!["Year"],
            Self::Columns => vec!["Name"],
            Self::Price(_) => vec!["Price per share", "Date"],
            Self::Estimate(_) => vec!["Quantity", "Method", "Specific lots"],
            Self::Import => vec!["As of", "Date order", "Column mapping"],
            Self::Plan(_) => vec!["Plan"],
            Self::Classify(_) | Self::Target => CLASSES.to_vec(),
        }
    }
}
pub(super) fn mix_payload(
    route: &Route,
    group: &str,
    symbol: Option<&str>,
    values: &[String],
    clear: bool,
) -> Result<Value, String> {
    let mut data = json!({});
    if let Some(s) = symbol {
        data["symbol"] = json!(s)
    } else if let Some(id) = account(route) {
        data["account_id"] = json!(id)
    } else if !group.is_empty() {
        data["group"] = json!(group)
    }
    let mut mix = json!({});
    let mut sum = 0i128;
    if !clear {
        for (key, v) in CLASSES.iter().zip(values) {
            if v.is_empty() {
                continue;
            }
            if v.len() > 15 {
                return Err("Use percentages from 0 to 100.".into());
            }
            let units = crate::bills::form::to_units(v)
                .filter(|v| (0..=1_000_000).contains(v))
                .ok_or("Use percentages from 0 to 100.")?;
            sum += units;
            if units > 0 {
                mix[*key] = json!(v)
            }
        }
        if sum != 1_000_000 {
            return Err("The percentages must add up to 100.".into());
        }
    }
    data["mix"] = if clear { Value::Null } else { mix };
    Ok(data)
}
pub(super) fn estimate(values: &[String]) -> Result<Value, String> {
    let mut body = json!({"quantity":values[0]});
    if values[0].is_empty() {
        return Err("Enter the quantity to sell.".into());
    }
    if !values[2].is_empty() {
        if !values[1].is_empty() {
            return Err("Choose a method or specific lots.".into());
        }
        let mut lots = vec![];
        for item in values[2].split(',') {
            let (id, qty) = item
                .split_once('=')
                .ok_or("Use lot ID=quantity, separated by commas.")?;
            lots.push(json!({"lot_id":id.trim(),"quantity":qty.trim()}))
        }
        body["lots"] = json!(lots)
    } else if !values[1].is_empty() {
        let method = values[1].to_lowercase();
        if !matches!(method.as_str(), "fifo" | "lifo" | "hifo") {
            return Err("Choose FIFO, LIFO or HIFO.".into());
        }
        body["method"] = json!(method)
    }
    Ok(body)
}
/// The portfolio's asset-class parts override the account line with a scaled one.
pub(super) fn part_line<'a>(account: &'a Value, part: &'a Value) -> Option<&'a Value> {
    if part["scaled"].is_object() {
        return Some(&part["scaled"]);
    }
    account["lines"]
        .as_array()?
        .get(usize::try_from(part["line"].as_u64()?).ok()?)
}
