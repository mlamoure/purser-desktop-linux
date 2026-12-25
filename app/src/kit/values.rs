//! One way to write every value (DESIGN.md §17.4 "Values", proposal K2). No page prints a server
//! field: it passes the field through one of these and shows what comes back. The words are the
//! web's own (`frontend/src/lib/dates.ts`, `money.ts`, `relativeTime.ts`, `labels.ts`,
//! `names.ts`, `pages/spending/summary.ts` and `periods.ts`), so both apps say the same thing.
//!
//! Everything here is UI-free and works on strings: a day stays `YYYY-MM-DD` digits (no time
//! zone can move it), money stays a decimal string (never a float), and a missing value is "—".
//!
//! ```
//! use purser_desktop::kit::values as v;
//! assert_eq!(v::date("2026-12-24"), "Dec 24, 2026");
//! assert_eq!(v::date_in_year("2026-12-24", 2026), "Dec 24");
//! assert_eq!(v::month("2026-12"), "December 2026");
//! assert_eq!(v::period("2026-12-01", "2026-12-24"), "December 1 to 24, 2026");
//! assert_eq!(v::money(Some("284704.3500"), "USD"), "$284,704.35");
//! assert_eq!(v::units("30.0000000000"), "30");
//! assert_eq!(v::return_percent("23.7807"), "23.78%");
//! assert_eq!(v::share_of("3073.58", "5293.16").unwrap().label, "58%");
//! assert_eq!(v::change("-46.30", "November"), "$46.30 less than November");
//! assert_eq!(v::choice(v::LOT_METHODS, Some("fifo")), "First in, first out");
//! assert_eq!(v::humanize("when_certain"), "When certain");
//! let names = v::Names::new([("expenses.dining", "Dining"), ("expenses.dining.coffee", "Coffee")]);
//! assert_eq!(names.with_parents("expenses.dining.coffee"), "Dining › Coffee");
//! ```

use crate::money::Amount;
use rust_decimal::{Decimal, RoundingStrategy};
use std::collections::HashMap;
use std::str::FromStr as _;

/// What a missing value shows.
pub const MISSING: &str = "—";

pub const MONTHS: [&str; 12] = [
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

// ---------------------------------------------------------------------------------------------
// Days, months and periods
// ---------------------------------------------------------------------------------------------

/// A calendar day's digits, checked: (year, month 1–12, day of that month).
pub fn ymd(day: &str) -> Option<(i32, u32, u32)> {
    let b = day.as_bytes();
    if b.len() != 10 || b[4] != b'-' || b[7] != b'-' {
        return None;
    }
    let y: i32 = day[..4].parse().ok()?;
    let m: u32 = day[5..7].parse().ok()?;
    let d: u32 = day[8..10].parse().ok()?;
    ((1..=12).contains(&m) && d >= 1 && d <= days_in_month(y, m)).then_some((y, m, d))
}

pub fn days_in_month(y: i32, m: u32) -> u32 {
    match m {
        2 if (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

fn short_month_name(m: u32) -> &'static str {
    &MONTHS[m as usize - 1][..3]
}

/// "2026-12-24" → "Dec 24, 2026" (the web's `formatDate`). "" → "—"; anything that is not a
/// day is shown as it is, so a malformed value is visible rather than hidden.
pub fn date(day: &str) -> String {
    match ymd(day) {
        Some((y, m, d)) => format!("{} {d}, {y}", short_month_name(m)),
        None if day.is_empty() => MISSING.into(),
        None => day.into(),
    }
}

/// [`date`] of an optional field.
pub fn date_opt(day: Option<&str>) -> String {
    date(day.unwrap_or_default())
}

/// A date in a list where every row is in `this_year`: "Dec 24"; another year keeps its year.
pub fn date_in_year(day: &str, this_year: i32) -> String {
    match ymd(day) {
        Some((y, m, d)) if y == this_year => format!("{} {d}", short_month_name(m)),
        _ => date(day),
    }
}

/// "2026-12-24" → "Dec 24": a day in a short list where the year is plain (the web's `shortDay`).
pub fn short_day(day: &str) -> String {
    ymd(day).map_or_else(
        || day.to_string(),
        |(_, m, d)| format!("{} {d}", short_month_name(m)),
    )
}

/// "2026-12-24" → "December 24, 2026".
pub fn long_day(day: &str) -> String {
    ymd(day).map_or_else(
        || day.to_string(),
        |(y, m, d)| format!("{} {d}, {y}", MONTHS[m as usize - 1]),
    )
}

/// A month: "2026-12" or a day in it → "December 2026".
pub fn month(month: &str) -> String {
    month_parts(month).map_or_else(
        || month.to_string(),
        |(y, m)| format!("{} {y}", MONTHS[m as usize - 1]),
    )
}

/// A month's short name for a chart label: "Dec", or "Dec 2026" with `with_year`.
pub fn short_month(month: &str, with_year: bool) -> String {
    match month_parts(month) {
        Some((y, m)) if with_year => format!("{} {y}", short_month_name(m)),
        Some((_, m)) => short_month_name(m).into(),
        None => month.into(),
    }
}

fn month_parts(s: &str) -> Option<(i32, u32)> {
    let ym = s.get(..7)?;
    if s.len() != 7 && ymd(s).is_none() {
        return None;
    }
    let (y, m) = ym.split_once('-')?;
    let (y, m): (i32, u32) = (y.parse().ok()?, m.parse().ok()?);
    (y.to_string().len() == 4 && (1..=12).contains(&m)).then_some((y, m))
}

/// A period in words (§17.4): "December 2026" for one whole month, "December 24, 2026" for one
/// day, "December 1 to 24, 2026" inside a month, "November 1 to December 24, 2026" inside a year,
/// "December 1, 2025 to March 3, 2026" across years.
pub fn period(start: &str, end: &str) -> String {
    period_in(start, end, None)
}

/// [`period`], leaving out the year where it is `this_year` (the comparison after a period that
/// already names it: "compared with November 1 to 24").
pub fn period_in(start: &str, end: &str, this_year: Option<i32>) -> String {
    let (Some((sy, sm, sd)), Some((ey, em, ed))) = (ymd(start), ymd(end)) else {
        return format!("{} to {}", date(start), date(end));
    };
    let year = |y: i32| {
        if this_year == Some(y) {
            String::new()
        } else {
            format!(", {y}")
        }
    };
    let name = |m: u32| MONTHS[m as usize - 1];
    if sy == ey && sm == em && sd == 1 && ed == days_in_month(ey, em) {
        return if this_year == Some(sy) {
            name(sm).into()
        } else {
            format!("{} {sy}", name(sm))
        };
    }
    if start == end {
        return format!("{} {sd}{}", name(sm), year(sy));
    }
    if sy == ey && sm == em {
        return format!("{} {sd} to {ed}{}", name(sm), year(ey));
    }
    if sy == ey {
        return format!("{} {sd} to {} {ed}{}", name(sm), name(em), year(ey));
    }
    format!("{} {sd}, {sy} to {} {ed}, {ey}", name(sm), name(em))
}

/// The previous period's name in "$46.30 more than November" (the web's `previousName`): its
/// month when it lies in one month (with the year when that is not `today`'s), its year when it
/// starts on January 1, otherwise "the period before".
pub fn previous_name(start: &str, end: &str, today: &str) -> String {
    let (Some((sy, sm, sd)), Some((ey, em, _))) = (ymd(start), ymd(end)) else {
        return "the period before".into();
    };
    let this_year = ymd(today).map(|(y, _, _)| y);
    if sy == ey && sm == em {
        let name = MONTHS[sm as usize - 1];
        return if Some(sy) == this_year {
            name.into()
        } else {
            format!("{name} {sy}")
        };
    }
    if sy == ey && sm == 1 && sd == 1 {
        return sy.to_string();
    }
    "the period before".into()
}

// ---------------------------------------------------------------------------------------------
// Times
// ---------------------------------------------------------------------------------------------

/// How long ago an instant was (the web's `relativeTime`, en-US, `numeric: "auto"`): "just now",
/// "14 minutes ago", "1 hour ago", "yesterday", "last week", "3 months ago". An instant ahead of
/// `now` reads as "just now".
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
            return match seconds / size {
                1 if !last.is_empty() => last.to_string(),
                1 => format!("1 {unit} ago"),
                n => format!("{n} {unit}s ago"),
            };
        }
    }
    "just now".into()
}

/// An instant on the clock (§17.4), in `zone`: "Today 9:42 PM", "Dec 19, 6:30 AM" this year,
/// "Dec 19, 2025, 6:30 AM" before it.
pub fn time_in<Tz: chrono::TimeZone>(unix: i64, now: i64, zone: &Tz) -> Option<String>
where
    Tz::Offset: std::fmt::Display,
{
    use chrono::Datelike as _;
    let at = chrono::DateTime::from_timestamp(unix, 0)?.with_timezone(zone);
    let today = chrono::DateTime::from_timestamp(now, 0)?.with_timezone(zone);
    let clock = at.format("%-I:%M %p");
    Some(if at.date_naive() == today.date_naive() {
        format!("Today {clock}")
    } else if at.year() == today.year() {
        format!("{}, {clock}", at.format("%b %-d"))
    } else {
        format!("{}, {clock}", at.format("%b %-d, %Y"))
    })
}

/// [`time_in`] in the desktop's own time zone (`TZ`, else `/etc/localtime`); `None` when
/// neither can be read, so the caller says [`relative_time`] alone.
pub fn local_time(unix: i64, now: i64) -> Option<String> {
    let tz_set = std::env::var_os("TZ").is_some_and(|v| !v.is_empty());
    if !tz_set && !std::path::Path::new("/etc/localtime").exists() {
        return None;
    }
    time_in(unix, now, &chrono::Local)
}

/// A server timestamp where recency is the point: "Today 6:02 AM · 5 minutes ago". "" → "—";
/// a timestamp that does not parse is shown as it is.
pub fn timestamp_ago(ts: &str, now: i64) -> String {
    if ts.is_empty() {
        return MISSING.into();
    }
    let Some(unix) = crate::accounts::parse_timestamp(ts) else {
        return ts.into();
    };
    let ago = relative_time(unix, now);
    match local_time(unix, now) {
        Some(clock) => format!("{clock} · {ago}"),
        None => ago,
    }
}

// ---------------------------------------------------------------------------------------------
// Money, units and percents
// ---------------------------------------------------------------------------------------------

/// Money in its currency (the web's `formatMoney`): "$284,704.35", "-€50.00", "¥1,200".
/// `None` or "" → "—"; a string that is not a decimal is shown as it is. Draw a negative
/// amount in the negative colour ([`is_negative`]).
pub fn money(value: Option<&str>, currency: &str) -> String {
    match value.map(str::trim) {
        None | Some("") => MISSING.into(),
        Some(v) => Amount::parse(v).map_or_else(|| v.to_string(), |a| a.display_in(currency)),
    }
}

/// [`money`] with a sign always ("+$5.00", "-$5.00"; zero gets none): a change, a variance.
pub fn money_signed(value: &str, currency: &str) -> String {
    let shown = money(Some(value), currency);
    if sign(value) > 0 {
        format!("+{shown}")
    } else {
        shown
    }
}

/// [`money`] as a screen reader should hear it: "minus $5.00".
pub fn money_spoken(value: Option<&str>, currency: &str) -> String {
    crate::money::spoken(money(value, currency))
}

/// -1, 0 or 1 by a decimal string's sign; 0 when it is not one.
pub fn sign(value: &str) -> i8 {
    match Amount::parse(value) {
        Some(a) if a.is_negative() => -1,
        Some(a) if a.is_positive() => 1,
        _ => 0,
    }
}

/// Below zero: the value to draw in the negative colour.
pub fn is_negative(value: &str) -> bool {
    sign(value) < 0
}

fn decimal(value: &str) -> Option<Decimal> {
    Decimal::from_str(value.trim().trim_start_matches('+')).ok()
}

fn group(int: &str) -> String {
    let mut out = String::with_capacity(int.len() + int.len() / 3);
    for (i, c) in int.chars().enumerate() {
        if i > 0 && (int.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// A decimal with exactly as many places as it carries (after rounding to `max_places`), its
/// thousands grouped: "30", "1,234.5", "-0.123457".
fn plain(d: Decimal, max_places: u32) -> String {
    let d = d
        .round_dp_with_strategy(max_places, RoundingStrategy::MidpointAwayFromZero)
        .normalize();
    let s = d.abs().to_string();
    let (int, frac) = s.split_once('.').unwrap_or((&s, ""));
    let sign = if d.is_sign_negative() && !d.is_zero() {
        "-"
    } else {
        ""
    };
    if frac.is_empty() {
        format!("{sign}{}", group(int))
    } else {
        format!("{sign}{}.{frac}", group(int))
    }
}

/// Shares and units (§17.4): as many decimals as the value has, up to six, never trailing
/// zeros: "30.0000000000" → "30", "12.5" → "12.5", "0.12345678" → "0.123457". "" → "—".
pub fn units(value: &str) -> String {
    if value.trim().is_empty() {
        return MISSING.into();
    }
    decimal(value).map_or_else(|| value.to_string(), |d| plain(d, 6))
}

/// A percent with `places` decimals: `percent("58.0712", 0)` → "58%".
pub fn percent(value: &str, places: u32) -> String {
    if value.trim().is_empty() {
        return MISSING.into();
    }
    match decimal(value) {
        Some(d) => {
            let d = d.round_dp_with_strategy(places, RoundingStrategy::MidpointAwayFromZero);
            let d = if d.is_zero() { Decimal::ZERO } else { d };
            format!("{:.*}%", places as usize, d)
        }
        None => value.to_string(),
    }
}

/// A return: two decimals ("23.7807" → "23.78%").
pub fn return_percent(value: &str) -> String {
    percent(value, 2)
}

/// A share of a whole, as a label and a bar width in whole percent (0–100).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Share {
    /// "58%", or "<1%" for a positive part whose share rounds to 0.
    pub label: String,
    pub width: u32,
}

/// A whole percent the server sent as a share label (the web's `sharePercent`).
pub fn share_percent(pct: Option<i64>, part: &str) -> Option<Share> {
    let pct = pct?;
    Some(Share {
        label: if pct == 0 && sign(part) > 0 {
            "<1%".into()
        } else {
            format!("{pct}%")
        },
        width: pct.clamp(0, 100) as u32,
    })
}

/// A part's share of a positive whole in whole percent, half up, exactly (the web's `shareOf`):
/// `None` when the whole is not positive; a negative part is 0%.
pub fn share_of(part: &str, whole: &str) -> Option<Share> {
    let w = decimal(whole).filter(|w| *w > Decimal::ZERO)?;
    let p = decimal(part)?;
    let pct = if p < Decimal::ZERO {
        0
    } else {
        let exact = p.checked_mul(Decimal::from(100))?.checked_div(w)?;
        exact
            .round_dp_with_strategy(0, RoundingStrategy::MidpointAwayFromZero)
            .try_into()
            .unwrap_or(i64::MAX)
    };
    share_percent(Some(pct), part)
}

/// A change from the period before, as a sentence (the web's `changeWords`): "$46.30 more
/// than November", "$18.20 less than November", "the same as November".
pub fn change(diff: &str, previous_name: &str) -> String {
    let Some(a) = Amount::parse(diff) else {
        return diff.to_string();
    };
    let amount = a.abs().display();
    if amount == "$0.00" {
        return format!("the same as {previous_name}");
    }
    if a.is_negative() {
        format!("{amount} less than {previous_name}")
    } else {
        format!("{amount} more than {previous_name}")
    }
}

/// The exact difference `current - previous` of two server totals, as a decimal string, for a
/// change the server does not send (the web's `moneyDifference`).
pub fn difference(current: &str, previous: &str) -> Option<String> {
    Some(
        decimal(current)?
            .checked_sub(decimal(previous)?)?
            .to_string(),
    )
}

/// "1 transaction", "3 transactions".
pub fn plural(n: i64, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

// ---------------------------------------------------------------------------------------------
// Choices and names
// ---------------------------------------------------------------------------------------------

/// A stored code as words, sentence case (the web's `humanize`): "credit_card" → "Credit card".
pub fn humanize(code: &str) -> String {
    let words = code
        .split(['_', '-', ' '])
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let mut c = words.chars();
    match c.next() {
        Some(first) => first.to_uppercase().chain(c).collect(),
        None => code.to_string(),
    }
}

/// A choice the server names in code, in its words: the label `map` gives it, else
/// [`humanize`]; `None` or "" → "—" (the web's `labelFor`).
pub fn choice(map: &[(&str, &str)], code: Option<&str>) -> String {
    match code {
        None | Some("") => MISSING.into(),
        Some(c) => map
            .iter()
            .find(|(k, _)| *k == c)
            .map_or_else(|| humanize(c), |(_, v)| (*v).to_string()),
    }
}

/// How a sale that names no lots draws on them (decision 370), as the account options say it.
pub const LOT_METHODS: &[(&str, &str)] = &[
    ("fifo", "First in, first out"),
    ("lifo", "Last in, first out"),
    ("hifo", "Highest cost first"),
];

/// A holding's tax treatment.
pub const TAX_TREATMENTS: &[(&str, &str)] = &[
    ("taxable", "Taxable"),
    ("tax_deferred", "Tax-deferred"),
    ("tax_free", "Tax-free"),
];

/// Rule kinds.
pub const RULE_TYPES: &[(&str, &str)] = &[
    ("categorize", "Categorize"),
    ("rename", "Rename payee"),
    ("transfer_link", "Link transfers"),
];

/// A ledger path's last label as words, the name of a path no list knows yet
/// ("expenses.dining.coffee_shops" → "Coffee shops"; the web's `pathLeafLabel`).
pub fn path_leaf(path: &str) -> String {
    humanize(path.rsplit('.').find(|s| !s.is_empty()).unwrap_or(path))
}

/// Ledger paths to names, from the accounts and categories the page read (the web's `namesFrom`).
#[derive(Clone, Debug, Default)]
pub struct Names {
    by_path: HashMap<String, String>,
}

impl Names {
    pub fn new<P: Into<String>, N: Into<String>>(pairs: impl IntoIterator<Item = (P, N)>) -> Self {
        Names {
            by_path: pairs
                .into_iter()
                .map(|(p, n)| (p.into(), n.into()))
                .collect(),
        }
    }

    /// A path's name; a path no list knows shows its last label as words, never the raw path.
    pub fn name(&self, path: &str) -> String {
        if path.is_empty() {
            return MISSING.into();
        }
        self.by_path
            .get(path)
            .cloned()
            .unwrap_or_else(|| path_leaf(path))
    }

    /// A name with its parents, where the name alone is unclear: "Dining › Coffee". The root
    /// (`expenses`, `income`, `assets`, …) is left out.
    pub fn with_parents(&self, path: &str) -> String {
        let labels: Vec<&str> = path.split('.').filter(|s| !s.is_empty()).collect();
        if labels.len() <= 2 {
            return self.name(path);
        }
        (2..=labels.len())
            .map(|n| self.name(&labels[..n].join(".")))
            .collect::<Vec<_>>()
            .join(" › ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates() {
        assert_eq!(date("2026-12-24"), "Dec 24, 2026");
        assert_eq!(date("2026-01-05"), "Jan 5, 2026");
        assert_eq!(date(""), "—");
        assert_eq!(date_opt(None), "—");
        assert_eq!(date("soon"), "soon");
        assert_eq!(date("2026-02-30"), "2026-02-30");
        assert_eq!(date("2028-02-29"), "Feb 29, 2028");
        assert_eq!(date_in_year("2026-12-24", 2026), "Dec 24");
        assert_eq!(date_in_year("2025-12-24", 2026), "Dec 24, 2025");
        assert_eq!(short_day("2026-12-01"), "Dec 1");
        assert_eq!(long_day("2026-12-01"), "December 1, 2026");
    }

    #[test]
    fn months() {
        assert_eq!(month("2026-12"), "December 2026");
        assert_eq!(month("2026-12-24"), "December 2026");
        assert_eq!(month("2026-13"), "2026-13");
        assert_eq!(month(""), "");
        assert_eq!(short_month("2026-01", true), "Jan 2026");
        assert_eq!(short_month("2026-02-01", false), "Feb");
    }

    #[test]
    fn periods() {
        assert_eq!(period("2026-12-01", "2026-12-31"), "December 2026");
        assert_eq!(period("2026-12-24", "2026-12-24"), "December 24, 2026");
        assert_eq!(period("2026-12-01", "2026-12-24"), "December 1 to 24, 2026");
        assert_eq!(
            period("2026-11-01", "2026-12-24"),
            "November 1 to December 24, 2026"
        );
        assert_eq!(
            period("2025-12-01", "2026-03-03"),
            "December 1, 2025 to March 3, 2026"
        );
        assert_eq!(
            period_in("2026-11-01", "2026-11-24", Some(2026)),
            "November 1 to 24"
        );
        assert_eq!(
            period_in("2026-11-01", "2026-11-30", Some(2026)),
            "November"
        );
        assert_eq!(
            period_in("2025-11-01", "2025-11-30", Some(2026)),
            "November 2025"
        );
        assert_eq!(period("x", "2026-01-01"), "x to Jan 1, 2026");
    }

    #[test]
    fn previous_names() {
        let today = "2026-12-24";
        assert_eq!(previous_name("2026-11-01", "2026-11-24", today), "November");
        assert_eq!(
            previous_name("2025-12-01", "2025-12-31", "2026-01-10"),
            "December 2025"
        );
        assert_eq!(previous_name("2025-01-01", "2025-12-24", today), "2025");
        assert_eq!(
            previous_name("2026-07-01", "2026-09-30", today),
            "the period before"
        );
        assert_eq!(previous_name("", "", today), "the period before");
    }

    #[test]
    fn times() {
        let now = 1_766_620_000; // 2025-12-24T23:46:40Z
        assert_eq!(relative_time(now - 5, now), "just now");
        assert_eq!(relative_time(now + 300, now), "just now");
        assert_eq!(relative_time(now - 180, now), "3 minutes ago");
        assert_eq!(relative_time(now - 3600, now), "1 hour ago");
        assert_eq!(relative_time(now - 86_400 - 5, now), "yesterday");
        assert_eq!(relative_time(now - 8 * 86_400, now), "last week");
        assert_eq!(relative_time(now - 70 * 86_400, now), "2 months ago");
        let utc = chrono::Utc;
        assert_eq!(
            time_in(now - 3600, now, &utc).as_deref(),
            Some("Today 10:46 PM")
        );
        assert_eq!(
            time_in(now - 5 * 86_400, now, &utc).as_deref(),
            Some("Dec 19, 11:46 PM")
        );
        assert_eq!(
            time_in(now - 400 * 86_400, now, &utc).as_deref(),
            Some("Nov 19, 2024, 11:46 PM")
        );
        assert_eq!(timestamp_ago("", now), "—");
        assert_eq!(timestamp_ago("later", now), "later");
        assert!(timestamp_ago("2025-12-24T23:41:40Z", now).ends_with("5 minutes ago"));
    }

    #[test]
    fn money_values() {
        assert_eq!(money(Some("284704.3500"), "USD"), "$284,704.35");
        assert_eq!(money(Some("-83.1250"), ""), "-$83.13");
        assert_eq!(money(Some("-0.004"), "USD"), "$0.00");
        assert_eq!(money(Some("0"), "USD"), "$0.00");
        assert_eq!(money(Some("-50"), "EUR"), "-€50.00");
        assert_eq!(money(Some("9.5"), "CHF"), "CHF\u{a0}9.50");
        assert_eq!(money(Some("1200"), "JPY"), "¥1,200");
        assert_eq!(money(None, "USD"), "—");
        assert_eq!(money(Some(" "), "USD"), "—");
        assert_eq!(money(Some("n/a"), "USD"), "n/a");
        assert_eq!(money_signed("5", "USD"), "+$5.00");
        assert_eq!(money_signed("-5", "USD"), "-$5.00");
        assert_eq!(money_signed("0", "USD"), "$0.00");
        assert_eq!(money_spoken(Some("-5"), "USD"), "minus $5.00");
        assert!(is_negative("-0.01"));
        assert!(!is_negative("-0"));
    }

    #[test]
    fn units_and_percents() {
        assert_eq!(units("30.0000000000"), "30");
        assert_eq!(units("12.50"), "12.5");
        assert_eq!(units("0.12345678"), "0.123457");
        assert_eq!(units("-1234.5"), "-1,234.5");
        assert_eq!(units("0"), "0");
        assert_eq!(units("-0.0000001"), "0");
        assert_eq!(units(""), "—");
        assert_eq!(units("abc"), "abc");
        assert_eq!(return_percent("23.7807"), "23.78%");
        assert_eq!(return_percent("-1.005"), "-1.01%");
        assert_eq!(return_percent("0"), "0.00%");
        assert_eq!(percent("58.07", 0), "58%");
        assert_eq!(percent("-0.2", 0), "0%");
        assert_eq!(percent("", 2), "—");
    }

    #[test]
    fn shares() {
        let s = share_of("3073.58", "5293.16").unwrap();
        assert_eq!((s.label.as_str(), s.width), ("58%", 58));
        assert_eq!(share_of("1", "1000").unwrap().label, "<1%");
        assert_eq!(share_of("-5", "100").unwrap().label, "0%");
        assert_eq!(share_of("5", "0"), None);
        assert_eq!(share_of("5", "-10"), None);
        assert_eq!(share_of("150", "100").unwrap().width, 100);
        assert_eq!(share_percent(Some(0), "0.01").unwrap().label, "<1%");
        assert_eq!(share_percent(Some(0), "0").unwrap().label, "0%");
        assert_eq!(share_percent(None, "1"), None);
    }

    #[test]
    fn changes() {
        assert_eq!(change("46.30", "November"), "$46.30 more than November");
        assert_eq!(change("-18.2", "November"), "$18.20 less than November");
        assert_eq!(change("0.001", "November"), "the same as November");
        assert_eq!(
            change("-3116.08", "the period before"),
            "$3,116.08 less than the period before"
        );
        assert_eq!(difference("10.50", "12.75").as_deref(), Some("-2.25"));
        assert_eq!(difference("x", "1"), None);
        assert_eq!(plural(1, "transaction", "transactions"), "1 transaction");
        assert_eq!(plural(0, "transaction", "transactions"), "0 transactions");
    }

    #[test]
    fn choices_and_names() {
        assert_eq!(humanize("when_certain"), "When certain");
        assert_eq!(humanize("active"), "Active");
        assert_eq!(humanize(""), "");
        assert_eq!(choice(LOT_METHODS, Some("fifo")), "First in, first out");
        assert_eq!(choice(LOT_METHODS, Some("spec_id")), "Spec id");
        assert_eq!(choice(LOT_METHODS, None), "—");
        assert_eq!(path_leaf("expenses.dining.coffee_shops"), "Coffee shops");
        let names = Names::new([
            ("expenses.dining", "Dining"),
            ("expenses.dining.coffee", "Coffee"),
        ]);
        assert_eq!(names.name("expenses.dining.coffee"), "Coffee");
        assert_eq!(names.name("equity.securities"), "Securities");
        assert_eq!(names.name(""), "—");
        assert_eq!(
            names.with_parents("expenses.dining.coffee"),
            "Dining › Coffee"
        );
        assert_eq!(names.with_parents("expenses.dining"), "Dining");
        assert_eq!(
            names.with_parents("expenses.travel.air_fare"),
            "Travel › Air fare"
        );
    }
}
