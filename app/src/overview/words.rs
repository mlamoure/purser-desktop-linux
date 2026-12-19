//! Everything the Overview says, in the web app's words (server main, `pages/Dashboard.tsx` and
//! `pages/overview/`): the date line, the bank feed line, the names of rows read across every
//! account, the split summary, the budget line, the forecast line and the unvested scenario.
//!
//! No figure is computed here: amounts are shown as the server sent them (a transfer read
//! across accounts is shown from its outgoing side, as the web does, by its sign only).

use super::wire::{ExpenseTotals, Named, Potential, Txn};
use crate::attention::words::day_number;
use crate::charts::read::{AlertKind, BalanceChart};
use crate::data::date_words;
use crate::money::Amount;
use std::collections::HashMap;

/// How many days ahead Coming up looks (`COMING_UP_DAYS`).
pub const COMING_UP_DAYS: i64 = 30;
/// How many rows Coming up and Recent transactions list.
pub const SHOWN: u32 = 8;
/// How many checking accounts Coming up names a forecast line for.
pub const CHECKING_SHOWN: usize = 2;
/// The estimate mark (`ESTIMATE_MARK`).
pub const ESTIMATE_MARK: &str = "≈";

const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];
const WEEKDAYS: [&str; 7] = [
    "Sunday",
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
];

fn parts(day: &str) -> Option<(i64, usize, u32)> {
    let mut it = day.get(..10)?.splitn(3, '-');
    let y = it.next()?.parse().ok()?;
    let m: usize = it.next()?.parse().ok()?;
    let d = it.next()?.parse().ok()?;
    (1..=12).contains(&m).then_some((y, m, d))
}

/// "2026-11-29" → "Sunday, November 29, 2026" (`longDate`).
pub fn long_date(day: &str) -> String {
    let (Some((y, m, d)), Some(n)) = (parts(day), day_number(day)) else {
        return day.to_string();
    };
    // 1970-01-01 was a Thursday.
    let weekday = WEEKDAYS[(n + 4).rem_euclid(7) as usize];
    format!("{weekday}, {} {d}, {y}", MONTHS[m - 1])
}

/// "2026-11-29" → "November" (`monthName`).
pub fn month_name(day: &str) -> String {
    parts(day).map_or_else(|| day.to_string(), |(_, m, _)| MONTHS[m - 1].to_string())
}

/// "2026-12-01" → "Dec 1": a day in a short list where the year is plain (`shortDay`).
pub fn short_day(day: &str) -> String {
    parts(day).map_or_else(
        || day.to_string(),
        |(_, m, d)| format!("{} {d}", &MONTHS[m - 1][..3]),
    )
}

/// "2026-11-17" → "Nov 17, 2026" (`formatDate`).
pub fn format_date(day: &str) -> String {
    date_words(day, true).unwrap_or_else(|| day.to_string())
}

/// How long ago an instant was (`relativeTime`, en-US with `numeric: "auto"`): "just now",
/// "14 minutes ago", "1 hour ago", "yesterday", "last week", "3 months ago". An instant ahead
/// of `now` reads as "just now".
pub fn relative_time(unix: i64, now: i64) -> String {
    const UNITS: [(&str, i64, &str); 6] = [
        ("year", 365 * 24 * 3600, "last year"),
        ("month", 30 * 24 * 3600, "last month"),
        ("week", 7 * 24 * 3600, "last week"),
        ("day", 24 * 3600, "yesterday"),
        ("hour", 3600, ""),
        ("minute", 60, ""),
    ];
    let seconds = now - unix;
    if seconds < 60 {
        return "just now".into();
    }
    for (unit, size, last) in UNITS {
        if seconds >= size {
            let n = seconds / size;
            return match n {
                1 if !last.is_empty() => last.to_string(),
                1 => format!("1 {unit} ago"),
                n => format!("{n} {unit}s ago"),
            };
        }
    }
    "just now".into()
}

/// The Overview header's bank feed line: "Bank feed synced 2 minutes ago" from the newest
/// fetch of any connection, "Bank feed not synced yet"; `None` without a connection (nothing
/// is shown). The second value is the newest fetch, for its exact time.
pub fn feed_line(last_fetches: &[Option<String>], now: i64) -> Option<(String, Option<i64>)> {
    if last_fetches.is_empty() {
        return None;
    }
    let newest = last_fetches
        .iter()
        .flatten()
        .filter_map(|s| crate::accounts::parse_timestamp(s))
        .max();
    Some(match newest {
        Some(at) => (
            format!("Bank feed synced {}", relative_time(at, now)),
            Some(at),
        ),
        None => ("Bank feed not synced yet".into(), None),
    })
}

/// Names for paths: accounts and categories by name, any other path by its last label
/// (`usePathNames`, `pathLeafLabel`).
#[derive(Clone, Debug, Default)]
pub struct Names {
    by_path: HashMap<String, String>,
    ids: HashMap<String, String>,
}

impl Names {
    pub fn new<'a>(lists: impl IntoIterator<Item = &'a [Named]>) -> Names {
        let mut n = Names::default();
        for list in lists {
            for a in list {
                if a.path.is_empty() {
                    continue;
                }
                n.by_path.entry(a.path.clone()).or_insert(a.name.clone());
                if !a.id.is_empty() {
                    n.ids.entry(a.path.clone()).or_insert(a.id.clone());
                }
            }
        }
        n
    }

    pub fn name(&self, path: &str) -> String {
        self.by_path
            .get(path)
            .cloned()
            .unwrap_or_else(|| crate::bills::rows::path_leaf_label(path))
    }

    /// The id of the account at `path`, when it is one.
    pub fn account_id(&self, path: &str) -> Option<&str> {
        self.ids.get(path).map(String::as_str)
    }
}

/// A row of a list read across every account (`acrossAccountsRow`): its amount signed for its
/// own account, and "Transfer to/from <account>" for a transfer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RowView {
    pub amount: Option<Amount>,
    pub transfer: Option<String>,
}

pub fn across_accounts(t: &Txn, names: &Names) -> RowView {
    let mut amount = t.amount.as_deref().and_then(Amount::parse);
    let to = t
        .is_transfer
        .then_some(t.transfer_account_path.as_deref())
        .flatten();
    // The server's outgoing-side view: the amount is the size, money out.
    if to.is_some()
        && t.split_account_path.is_none()
        && let Some(a) = &amount
        && a.is_positive()
    {
        amount = Some(a.negated());
    }
    let credit = amount.as_ref().is_some_and(Amount::is_positive);
    RowView {
        transfer: to.map(|p| {
            let name = names.name(p);
            if credit {
                format!("Transfer from {name}")
            } else {
                format!("Transfer to {name}")
            }
        }),
        amount,
    }
}

/// A transfer's second line: its payee, then its memo, without a repeat of the name
/// (`transferSecondLine`, purser#1487).
pub fn transfer_second_line(
    payee: Option<&str>,
    memo: Option<&str>,
    label: &str,
) -> Option<String> {
    let mut said = vec![label.trim().to_lowercase()];
    let mut parts = Vec::new();
    for raw in [payee, memo].into_iter().flatten() {
        let text = raw.trim();
        if text.is_empty() || said.contains(&text.to_lowercase()) {
            continue;
        }
        said.push(text.to_lowercase());
        parts.push(text.to_string());
    }
    (!parts.is_empty()).then(|| parts.join(" · "))
}

fn split_lines(t: &Txn) -> Vec<crate::splits::Line<'_>> {
    t.split_brief
        .iter()
        .map(|l| crate::splits::Line {
            target: &l.target,
            amount: &l.amount,
            unbacked: l.unbacked,
        })
        .collect()
}

/// A split row's category cell: its main line and the count of the others ("Groceries +2"),
/// and every line ("Groceries -$40.00; …") (`splitSummary`).
pub fn split_summary(t: &Txn, names: &Names) -> (String, String) {
    crate::splits::summary(
        &split_lines(t),
        t.split_lines,
        t.amount.as_deref(),
        &|p: &str| names.name(p),
        "",
    )
}

/// The split card a split row's category shows on hover and keyboard focus (`splitCard`, with
/// no "click to" line: the text is not a control here). Read across accounts, the bank amount
/// is on the split's own account (the row's account when the server names none).
pub fn split_card(t: &Txn, names: &Names) -> Option<crate::splits::Card> {
    let own = t
        .split_account_path
        .as_deref()
        .or(t.account_path.as_deref())
        .unwrap_or_default();
    crate::splits::card(&split_lines(t), &names.name(own), None, &|p: &str| {
        names.name(p)
    })
}

/// An amount in a list: money in with a plus, an estimate marked "≈" with a typographic minus
/// (`formatMoney` with `signDisplay`, `formatEstimate`).
pub fn amount_words(amount: Option<&Amount>, estimate: bool) -> String {
    let Some(a) = amount else {
        return "—".into();
    };
    if estimate {
        return format!("{ESTIMATE_MARK} {}", a.display().replacen('-', "−", 1));
    }
    if a.is_positive() {
        format!("+{}", a.display())
    } else {
        a.display()
    }
}

/// What a screen reader hears for an amount in a list.
pub fn amount_spoken(amount: Option<&Amount>, estimate: bool) -> String {
    match amount {
        None => "no amount".into(),
        Some(a) if estimate => format!("estimated {}", a.spoken()),
        Some(a) if a.is_positive() => format!("plus {}", a.display()),
        Some(a) => a.spoken(),
    }
}

/// The Spending card's budget line (exactly one active budget): "Budget: $820.00 of
/// $1,200.00, $380.00 left", or "…, $40.00 over" (the second value: over).
pub fn budget_line(e: &ExpenseTotals) -> Option<(String, bool)> {
    let actual = Amount::parse(&e.actual)?;
    let budget = Amount::parse(&e.budget)?;
    let variance = Amount::parse(&e.variance)?;
    let over = variance.is_negative();
    let rest = if over {
        format!("{} over", variance.abs().display())
    } else {
        format!("{} left", variance.display())
    };
    Some((
        format!(
            "Budget: {} of {}, {rest}",
            actual.display(),
            budget.display()
        ),
        over,
    ))
}

/// Coming up's line for one checking account, from its balance chart read with the forecast
/// alone: each line the forecast crosses with its first day, or how low it stays (the second
/// value: a warning). `None` before the read has a lowest point.
pub fn forecast_line(name: &str, currency: &str, chart: &BalanceChart) -> Option<(String, bool)> {
    let low = chart.tiles.lowest.as_ref()?;
    let money = |m: &crate::charts::read::Money| m.amount().display_in(currency);
    let mut crossings: Vec<_> = chart
        .alerts
        .iter()
        .filter(|a| matches!(a.kind, AlertKind::BelowMinimum | AlertKind::BelowZero))
        .collect();
    crossings.sort_by(|a, b| {
        a.date.cmp(&b.date).then_with(|| {
            (a.kind != AlertKind::BelowMinimum).cmp(&(b.kind != AlertKind::BelowMinimum))
        })
    });
    let line = |a: &crate::charts::read::Alert| match a.kind {
        AlertKind::BelowZero => "below zero".to_string(),
        _ => format!(
            "below its minimum balance of {}",
            a.threshold
                .as_ref()
                .map(money)
                .unwrap_or_else(|| "—".into())
        ),
    };
    let now: Vec<String> = crossings
        .iter()
        .filter(|a| a.opening)
        .map(|a| line(a))
        .collect();
    let ahead: Vec<String> = crossings
        .iter()
        .filter(|a| !a.opening)
        .map(|a| format!("{} on {}", line(a), format_date(a.date.as_str())))
        .collect();
    let mut words = Vec::new();
    if !now.is_empty() {
        words.push(format!("is {} now", now.join(" and ")));
    }
    if !ahead.is_empty() {
        words.push(format!("falls {}", ahead.join(" and ")));
    }
    Some(if words.is_empty() {
        (
            format!(
                "{name} stays above {} for the next {COMING_UP_DAYS} days.",
                money(&low.value)
            ),
            false,
        )
    } else {
        (
            format!(
                "{name} {}, lowest {} on {}.",
                words.join(" and "),
                money(&low.value),
                format_date(low.date.as_str())
            ),
            true,
        )
    })
}

/// The unvested-stock scenario under the net worth's owned totals (`UnvestedValue`); `None`
/// when there are no unvested awards.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unvested {
    /// "Including unvested" and its figure.
    pub net_worth: String,
    /// "Assets including unvested" and its figure.
    pub assets: String,
    /// "Valuation incomplete".
    pub incomplete: bool,
    /// "Stale prices: ACME, INIT."
    pub stale: Option<String>,
    /// The disclosure's summary: "Unvested stock: $12,000.00".
    pub summary: String,
    /// What the disclosure says when opened.
    pub details: Vec<String>,
}

fn money_or_dash(v: Option<&str>) -> String {
    v.and_then(Amount::parse)
        .map_or_else(|| "—".into(), |a| a.display())
}

pub fn unvested(p: &Potential) -> Option<Unvested> {
    if p.complete && p.unvested_awards == 0 {
        return None;
    }
    let mut details = vec![
        "If all captured awards vest, at recorded stock prices and before tax withholding."
            .to_string(),
    ];
    if !p.complete {
        let mut s = format!(
            "Known priced awards: {}.",
            money_or_dash(p.known_unvested_value.as_deref())
        );
        if p.unknown_quantity_awards > 0 {
            s.push_str(&format!(
                " {} award(s) have unknown remaining units.",
                p.unknown_quantity_awards
            ));
        }
        if !p.unpriced_symbols.is_empty() {
            s.push_str(&format!(
                " No usable price for {}.",
                p.unpriced_symbols.join(", ")
            ));
        }
        if p.unsupported_currency_awards > 0 {
            s.push_str(" Some awards need currency conversion.");
        }
        details.push(s);
    }
    let mut dates = String::new();
    if let Some(d) = &p.oldest_price_as_of {
        dates.push_str(&format!("Oldest price: {}", format_date(d)));
    }
    if let Some(d) = &p.next_vest_date {
        if !dates.is_empty() {
            dates.push(' ');
        }
        dates.push_str(&format!("· Next scheduled vest: {}", format_date(d)));
    }
    if !dates.is_empty() {
        details.push(dates);
    }
    Some(Unvested {
        net_worth: money_or_dash(p.potential_net_worth.as_deref()),
        assets: money_or_dash(p.potential_assets.as_deref()),
        incomplete: !p.complete,
        stale: (!p.stale_price_symbols.is_empty())
            .then(|| format!("Stale prices: {}.", p.stale_price_symbols.join(", "))),
        summary: format!(
            "Unvested stock: {}",
            money_or_dash(p.unvested_value.as_deref())
        ),
        details,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn txn(json: serde_json::Value) -> Txn {
        serde_json::from_value(json).unwrap()
    }

    #[test]
    fn dates_read_as_the_web_writes_them() {
        assert_eq!(long_date("2026-11-29"), "Sunday, November 29, 2026");
        assert_eq!(long_date("2026-12-14"), "Monday, December 14, 2026");
        assert_eq!(month_name("2026-12-14"), "December");
        assert_eq!(short_day("2026-12-01"), "Dec 1");
        assert_eq!(format_date("2026-11-17"), "Nov 17, 2026");
    }

    #[test]
    fn relative_time_uses_the_web_words() {
        let now = 1_000_000_000;
        assert_eq!(relative_time(now - 10, now), "just now");
        assert_eq!(relative_time(now + 300, now), "just now");
        assert_eq!(relative_time(now - 60, now), "1 minute ago");
        assert_eq!(relative_time(now - 14 * 60, now), "14 minutes ago");
        assert_eq!(relative_time(now - 2 * 3600, now), "2 hours ago");
        assert_eq!(relative_time(now - 30 * 3600, now), "yesterday");
        assert_eq!(relative_time(now - 8 * 86_400, now), "last week");
        assert_eq!(relative_time(now - 70 * 86_400, now), "2 months ago");
    }

    #[test]
    fn feed_line_names_the_newest_fetch() {
        let now = crate::accounts::parse_timestamp("2026-12-14T15:00:00Z").unwrap();
        assert_eq!(feed_line(&[], now), None);
        assert_eq!(
            feed_line(&[None], now).unwrap().0,
            "Bank feed not synced yet"
        );
        let line = feed_line(
            &[
                Some("2026-12-14T10:00:00Z".into()),
                Some("2026-12-14T14:58:00Z".into()),
            ],
            now,
        )
        .unwrap();
        assert_eq!(line.0, "Bank feed synced 2 minutes ago");
    }

    #[test]
    fn a_transfer_reads_from_its_outgoing_side() {
        let names = Names::new([&[Named {
            id: "a2".into(),
            name: "Rainy Day Savings".into(),
            path: "assets.savings".into(),
            account_type: "savings".into(),
            currency: "USD".into(),
        }][..]]);
        let t = txn(
            serde_json::json!({"id": "t1", "date": "2026-12-15", "amount": "250.00",
            "is_transfer": true, "transfer_account_path": "assets.savings",
            "payee": "Transfer assets.checking -> assets.savings"}),
        );
        let v = across_accounts(&t, &names);
        assert_eq!(v.transfer.as_deref(), Some("Transfer to Rainy Day Savings"));
        assert_eq!(v.amount.unwrap().decimal(), "-250.00");
        // The payee and the memo, never a repeat of the name (purser#1487).
        assert_eq!(
            transfer_second_line(
                t.payee.as_deref(),
                Some("rent pot"),
                "Transfer to Rainy Day Savings"
            ),
            Some("Transfer assets.checking -> assets.savings · rent pot".into())
        );
        assert_eq!(
            transfer_second_line(
                Some("transfer to rainy day savings"),
                None,
                "Transfer to Rainy Day Savings"
            ),
            None
        );
        assert_eq!(
            transfer_second_line(Some("Monthly saving"), Some("Monthly saving"), "x"),
            Some("Monthly saving".into())
        );
    }

    #[test]
    fn split_summary_names_the_main_line() {
        let names = Names::default();
        let t = txn(
            serde_json::json!({"id": "t1", "date": "2026-12-15", "amount": "-100.00",
            "split_lines": 3, "split_brief": [
                {"target": "expenses.home", "amount": "-20.00"},
                {"target": "expenses.food.groceries", "amount": "-70.00"},
                {"target": "[assets.savings]", "amount": "-10.00", "unbacked": true}]}),
        );
        let (label, lines) = split_summary(&t, &names);
        assert_eq!(label, "Groceries +2");
        assert_eq!(
            lines,
            "Home -$20.00; Groceries -$70.00; To Savings -$10.00 (waiting for its bank row)"
        );
    }

    #[test]
    fn amounts_and_estimates() {
        let a = Amount::parse("-95.00").unwrap();
        assert_eq!(amount_words(Some(&a), true), "≈ −$95.00");
        assert_eq!(amount_words(Some(&a), false), "-$95.00");
        let b = Amount::parse("3100").unwrap();
        assert_eq!(amount_words(Some(&b), false), "+$3,100.00");
        assert_eq!(amount_words(None, false), "—");
    }

    #[test]
    fn budget_line_says_left_or_over() {
        let e = ExpenseTotals {
            actual: "820.00".into(),
            budget: "1200.00".into(),
            variance: "380.00".into(),
        };
        assert_eq!(
            budget_line(&e).unwrap(),
            ("Budget: $820.00 of $1,200.00, $380.00 left".into(), false)
        );
        let e = ExpenseTotals {
            variance: "-40.5".into(),
            ..e
        };
        assert_eq!(
            budget_line(&e).unwrap().0,
            "Budget: $820.00 of $1,200.00, $40.50 over"
        );
    }

    #[test]
    fn unvested_is_nothing_without_awards() {
        let p = Potential {
            complete: true,
            ..Potential::default()
        };
        assert_eq!(unvested(&p), None);
        let p = Potential {
            complete: false,
            unvested_awards: 2,
            potential_net_worth: Some("150000.00".into()),
            unvested_value: Some("12000".into()),
            known_unvested_value: Some("9000".into()),
            unpriced_symbols: vec!["INIT".into()],
            stale_price_symbols: vec!["ACME".into()],
            ..Potential::default()
        };
        let u = unvested(&p).unwrap();
        assert_eq!(u.net_worth, "$150,000.00");
        assert!(u.incomplete);
        assert_eq!(u.stale.as_deref(), Some("Stale prices: ACME."));
        assert_eq!(u.summary, "Unvested stock: $12,000.00");
        assert_eq!(
            u.details[1],
            "Known priced awards: $9,000.00. No usable price for INIT."
        );
    }
}
