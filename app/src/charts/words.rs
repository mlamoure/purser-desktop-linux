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
