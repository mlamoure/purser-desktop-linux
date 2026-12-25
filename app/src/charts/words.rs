//! The words a chart uses for the server's vocabulary: range names, the extreme ("Lowest",
//! "Most owed"), alerts, a change, a share. Words are the app's (purser decision 335: "the words
//! for a change … and for a share under one percent ("<1%")"); every figure inside them is a
//! field of the read, formatted, never worked out.

use super::read::{Alert, AlertKind, Day, Money};
use crate::data::date_words;
use rust_decimal::{Decimal, RoundingStrategy};

/// A history window's button label (`3m` → `3M`), as the web app's range switch.
pub fn history_label(range: &str) -> String {
    match range {
        "ytd" => "YTD".into(),
        "all" => "All".into(),
        r => r.to_uppercase(),
    }
}

/// A history window as the summary leads with it (`3m` → `Past 3 months`).
pub fn history_phrase(range: &str) -> String {
    match range {
        "1m" => "Past month".into(),
        "3m" => "Past 3 months".into(),
        "6m" => "Past 6 months".into(),
        "ytd" => "This year".into(),
        "1y" => "Past year".into(),
        "5y" => "Past 5 years".into(),
        "10y" => "Past 10 years".into(),
        "all" => "All time".into(),
        r => r.to_string(),
    }
}

/// A forecast length's button label (`None` → `Off`, `30` → `30d`, `365` → `1Y`).
pub fn forecast_label(days: Option<u32>) -> String {
    match days {
        None => "Off".into(),
        Some(365) => "1Y".into(),
        Some(d) => format!("{d}d"),
    }
}

/// `Next 30 days`.
pub fn forecast_phrase(days: u32) -> String {
    match days {
        1 => "Next day".into(),
        365 => "Next year".into(),
        d => format!("Next {d} days"),
    }
}

/// `Dec 18, 2026`.
pub fn day(d: &Day) -> String {
    date_words(d.as_str(), true).unwrap_or_else(|| d.as_str().to_string())
}

/// `December 18, 2026`, for speech.
pub fn day_long(d: &Day) -> String {
    date_words(d.as_str(), false).unwrap_or_else(|| d.as_str().to_string())
}

/// The plot's extreme by its kind: the lowest balance, or on a card or loan the most owed.
pub fn extreme(owed: bool) -> &'static str {
    if owed { "Most owed" } else { "Lowest" }
}

/// A change with its sign always shown: `+$788.12`, `-$202.88`.
pub fn signed(m: &Money) -> String {
    let shown = m.display();
    if m.is_negative() || shown == "$0.00" {
        shown
    } else {
        format!("+{shown}")
    }
}

/// A percent the server sent as a decimal string (`"18.72"`), shown to two places with its
/// sign: `+18.72%`. Rounding for display only (half away from zero).
pub fn percent(m: &Money) -> String {
    let d = m
        .decimal()
        .round_dp_with_strategy(2, RoundingStrategy::MidpointAwayFromZero);
    let s = format!("{:.2}", d.abs());
    if d.is_sign_negative() && d != Decimal::ZERO {
        format!("-{s}%")
    } else if d == Decimal::ZERO {
        format!("{s}%")
    } else {
        format!("+{s}%")
    }
}

/// A whole-percent share: `55%`, and `<1%` for a share the server rounded to zero while the
/// amount is not zero.
pub fn share(share_pct: Option<u32>, total: &Money) -> Option<String> {
    let p = share_pct?;
    Some(if p == 0 && total.display() != "$0.00" {
        "<1%".into()
    } else {
        format!("{p}%")
    })
}

/// The alert under the chart, as the web app's Balance card says it (purser decision 334):
/// "Falls below your $2,000.00 minimum on Dec 18, 2026." Opening alerts are dated today:
/// "Is below zero now."
pub fn alert(a: &Alert, credit_limit: Option<&Money>) -> Option<String> {
    let when = day(&a.date);
    let threshold = a.threshold.as_ref().map(Money::display);
    Some(match (a.kind, a.opening) {
        (AlertKind::BelowZero, true) => "Is below zero now.".into(),
        (AlertKind::BelowZero, false) => format!("Falls below zero on {when}."),
        (AlertKind::BelowMinimum, true) => match threshold {
            Some(t) => format!("Is below your {t} minimum now."),
            None => "Is below its minimum now.".into(),
        },
        (AlertKind::BelowMinimum, false) => match threshold {
            Some(t) => format!("Falls below your {t} minimum on {when}."),
            None => format!("Falls below its minimum on {when}."),
        },
        (AlertKind::OverLimit, opening) => {
            let limit = credit_limit
                .map(|l| format!("its {} credit limit", l.display()))
                .unwrap_or_else(|| "its credit limit".into());
            if opening {
                format!("Is over {limit} now.")
            } else {
                format!("Goes over {limit} on {when}.")
            }
        }
        (AlertKind::Other, _) => return None,
    })
}

/// A short alert tag for the hover card of the alert's own day.
pub fn alert_tag(a: &Alert) -> Option<&'static str> {
    Some(match (a.kind, a.opening) {
        (AlertKind::BelowZero, false) => "First day below zero",
        (AlertKind::BelowZero, true) => "Below zero now",
        (AlertKind::BelowMinimum, false) => "First day below the minimum",
        (AlertKind::BelowMinimum, true) => "Below the minimum now",
        (AlertKind::OverLimit, false) => "First day over the limit",
        (AlertKind::OverLimit, true) => "Over the limit now",
        (AlertKind::Other, _) => return None,
    })
}

/// "minus $45.10" for speech.
pub fn spoken(m: &Money) -> String {
    m.amount().spoken()
}

/// The currency's sign as the money module writes it (`$`, `€`, `CA$`, `CHF `).
fn symbol(currency: &str) -> String {
    let zero = crate::money::Amount::parse("0")
        .expect("zero parses")
        .display_in(currency);
    zero.trim_end_matches("0.00").to_string()
}

/// A value-axis label in short form, as the web's `formatMoneyCompact`: `$9k`, `$2.1k`,
/// `-$450`, `$1.25M`. Thousands keep one decimal, millions and billions two, smaller values
/// none; trailing zeros go, and a value that rounds to 1,000 of its unit takes the next
/// (`$999,999` is `$1M`). Rounding for display only (half away from zero).
pub fn compact(value: Decimal, currency: &str) -> String {
    const SCALES: [(u32, &str, u32); 3] = [(9, "B", 2), (6, "M", 2), (3, "k", 1)];
    let magnitude = value.abs();
    let digits = magnitude.trunc().to_string().trim_start_matches('0').len() as u32;
    let shift = |(power, unit, places): (u32, &'static str, u32)| {
        let scaled = magnitude / Decimal::from(10u64.pow(power));
        (
            scaled.round_dp_with_strategy(places, RoundingStrategy::MidpointAwayFromZero),
            unit,
        )
    };
    let at = SCALES.iter().position(|(power, ..)| digits > *power);
    let (mut shown, mut unit) = match at {
        Some(i) => shift(SCALES[i]),
        None => (
            magnitude.round_dp_with_strategy(0, RoundingStrategy::MidpointAwayFromZero),
            "",
        ),
    };
    let bigger = match at {
        Some(i) => i.checked_sub(1),
        None => Some(SCALES.len() - 1),
    };
    if shown >= Decimal::from(1000)
        && let Some(b) = bigger
    {
        (shown, unit) = shift(SCALES[b]);
    }
    let text = shown.normalize().to_string();
    let (int, frac) = text.split_once('.').unwrap_or((&text, ""));
    let mut grouped = String::new();
    for (i, c) in int.chars().enumerate() {
        if i > 0 && (int.len() - i) % 3 == 0 {
            grouped.push(',');
        }
        grouped.push(c);
    }
    let sign = if value.is_sign_negative() && !shown.is_zero() {
        "-"
    } else {
        ""
    };
    let frac = if frac.is_empty() {
        String::new()
    } else {
        format!(".{frac}")
    };
    format!("{sign}{}{grouped}{frac}{unit}", symbol(currency))
}

/// An amount in whole units, as the web's budget bars write it: `$106`, `$3,074`, `-$31`.
/// Rounding for display only (half away from zero).
pub fn whole(m: &Money, currency: &str) -> String {
    let d = m
        .decimal()
        .round_dp_with_strategy(0, RoundingStrategy::MidpointAwayFromZero);
    let shown = crate::money::Amount::parse(&d.to_string())
        .map(|a| a.display_in(currency))
        .unwrap_or_else(|| m.display());
    shown.trim_end_matches(".00").to_string()
}

/// A whole-unit amount with its sign always shown: `+$3,629`, `-$12`.
pub fn whole_signed(m: &Money, currency: &str) -> String {
    let shown = whole(m, currency);
    if shown.starts_with('-') || shown.trim_start_matches(|c: char| !c.is_ascii_digit()) == "0" {
        shown
    } else {
        format!("+{shown}")
    }
}

/// A fraction the server sent as growth (`0.081234`) as a percent with two decimals, as a
/// return is written (DESIGN.md §17.4): `8.12%`. Rounding for display only.
pub fn growth_percent(fraction: Decimal) -> String {
    let p = (fraction * Decimal::ONE_HUNDRED)
        .round_dp_with_strategy(2, RoundingStrategy::MidpointAwayFromZero);
    let p = if p.is_zero() { Decimal::ZERO } else { p };
    format!("{p:.2}%")
}

/// A share in percent on the value axis, with as few decimals as it needs: `25%`, `2.5%`.
pub fn axis_percent(percent: Decimal) -> String {
    format!(
        "{}%",
        percent
            .round_dp_with_strategy(2, RoundingStrategy::MidpointAwayFromZero)
            .normalize()
    )
}

/// A month on a monthly chart's axis: "Dec", with the year on the chart's first month and on
/// each January ("Jan 2027"), as the web's Spending chart labels its months.
pub fn month_label(year: i32, month: u32, first: bool) -> String {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let name = MONTHS[(month.clamp(1, 12) - 1) as usize];
    if first || month == 1 {
        format!("{name} {year}")
    } else {
        name.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::str::FromStr as _;

    fn d(s: &str) -> Decimal {
        Decimal::from_str(s).unwrap()
    }

    #[test]
    fn compact_writes_the_webs_short_amounts() {
        for (v, want) in [
            ("9000", "$9k"),
            ("2100.00", "$2.1k"),
            ("18749.99", "$18.7k"),
            ("14640.00", "$14.6k"),
            ("-450.40", "-$450"),
            ("0.30", "$0"),
            ("-0.30", "$0"),
            ("999999", "$1M"),
            ("999.6", "$1k"),
            ("1250000", "$1.25M"),
            ("462500.00", "$462.5k"),
            ("3000000000", "$3B"),
        ] {
            assert_eq!(compact(d(v), "USD"), want, "{v}");
        }
        assert_eq!(compact(d("2100"), "EUR"), "€2.1k");
    }

    #[test]
    fn whole_amounts_round_half_away_from_zero() {
        let m = |s: &str| Money::parse(s).unwrap();
        assert_eq!(whole(&m("105.62"), "USD"), "$106");
        assert_eq!(whole(&m("75.00"), "USD"), "$75");
        assert_eq!(whole(&m("3073.58"), "USD"), "$3,074");
        assert_eq!(whole(&m("-30.50"), "USD"), "-$31");
        assert_eq!(whole_signed(&m("3629.20"), "USD"), "+$3,629");
        assert_eq!(whole_signed(&m("-12.20"), "USD"), "-$12");
        assert_eq!(whole_signed(&m("0.20"), "USD"), "$0");
    }

    #[test]
    fn growth_is_a_return_with_two_decimals() {
        assert_eq!(growth_percent(d("0.237807")), "23.78%");
        assert_eq!(growth_percent(d("-0.02")), "-2.00%");
        assert_eq!(growth_percent(d("-0.00001")), "0.00%");
        assert_eq!(axis_percent(d("25.000")), "25%");
    }

    #[test]
    fn months_carry_the_year_on_the_first_and_on_january() {
        assert_eq!(month_label(2025, 12, true), "Dec 2025");
        assert_eq!(month_label(2026, 1, false), "Jan 2026");
        assert_eq!(month_label(2026, 2, false), "Feb");
    }
}
