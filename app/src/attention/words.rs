//! Every sentence Needs attention says, in the web app's words (server main:
//! `lib/attention.ts`, `AttentionTypes.tsx`, `LateBillActions.tsx`, `SuggestionCard.tsx`,
//! `register/Merge.tsx`). Pure functions, so the wording is tested without a window.
//!
//! Money is decimal strings; the little arithmetic the cards need (a difference, a percentage,
//! a sign) runs on `rust_decimal`, never on a float. Dates are ISO `YYYY-MM-DD` strings, and day
//! arithmetic is on the civil calendar.

use super::wire::{Bill, Resolution, Summary};
use crate::money::Amount;
use rust_decimal::Decimal;
use std::str::FromStr;

// ---- numbers, money and dates ------------------------------------------------------------------

/// "1 day", "3 days".
pub fn plural(n: i64, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// A decimal string as the person reads it (`-$1,234.50`); "—" when absent or unreadable.
pub fn money(value: Option<&str>) -> String {
    value
        .and_then(Amount::parse)
        .map(|a| a.display())
        .unwrap_or_else(|| "—".into())
}

/// As [`money`], with a sign always shown (`+$3.00`, `-$3.00`).
pub fn money_signed(value: &str) -> String {
    let shown = money(Some(value));
    if shown.starts_with('-') || shown == "—" {
        shown
    } else {
        format!("+{shown}")
    }
}

pub fn dec(value: &str) -> Option<Decimal> {
    Decimal::from_str(value.trim().trim_start_matches('+')).ok()
}

/// A decimal back to the string the server reads.
pub fn dec_string(d: Decimal) -> String {
    d.normalize().to_string()
}

/// `2026-12-13` → `Dec 13, 2026` (the web's `formatDate`).
pub fn date(iso: &str) -> String {
    crate::data::date_words(iso, true).unwrap_or_else(|| iso.to_string())
}

/// A compact comparison date, retaining the year when the rows span years.
pub fn comparison_date(iso: &str, other: &str) -> String {
    let full = date(iso);
    if iso
        .get(..4)
        .zip(other.get(..4))
        .is_some_and(|(a, b)| a == b)
    {
        full.split_once(", ")
            .map_or(full.as_str(), |(day, _)| day)
            .into()
    } else {
        full
    }
}

/// A suggestion's headline as the person reads it. The server writes it for agents too, with its
/// amounts to the cent ("monthly -11.99", an estimate's "≈ \u{2212}95.00") and its dates as
/// `2026-12-13`; those words, standing alone, are written as every other value (§17.4).
pub fn headline(text: &str) -> String {
    text.split(' ')
        .map(|word| {
            let core = word
                .trim_start_matches('(')
                .trim_end_matches([')', ',', ';', ':', '.']);
            let shown = if core.len() == 10 && day_number(core).is_some() {
                date(core)
            } else if to_the_cent(core) {
                money(Some(&core.replace('\u{2212}', "-")))
            } else {
                return word.to_string();
            };
            word.replacen(core, &shown, 1)
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Whether a word is a plain amount with cents: "2400.00", "-11.99".
fn to_the_cent(word: &str) -> bool {
    word.trim_start_matches(['-', '\u{2212}'])
        .split_once('.')
        .is_some_and(|(whole, cents)| {
            let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
            digits(whole) && cents.len() == 2 && digits(cents)
        })
}

/// Days since 1970-01-01 of an ISO date (Howard Hinnant's civil algorithm).
pub fn day_number(iso: &str) -> Option<i64> {
    let mut it = iso.get(..10)?.splitn(3, '-');
    let y: i64 = it.next()?.parse().ok()?;
    let m: i64 = it.next()?.parse().ok()?;
    let d: i64 = it.next()?.parse().ok()?;
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Some(era * 146_097 + doe - 719_468)
}

/// The ISO date of a day number.
pub fn from_day_number(z: i64) -> String {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}")
}

pub fn add_days(iso: &str, n: i64) -> String {
    day_number(iso)
        .map(|d| from_day_number(d + n))
        .unwrap_or_else(|| iso.to_string())
}

pub fn days_between(from: &str, to: &str) -> i64 {
    match (day_number(from), day_number(to)) {
        (Some(a), Some(b)) => b - a,
        _ => 0,
    }
}

/// A date a person typed, as an ISO date: `2026-12-13`, or `12/13/2026`.
pub fn parse_typed_date(text: &str) -> Option<String> {
    let t = text.trim();
    if day_number(t).is_some() && t.len() == 10 {
        return Some(t.to_string());
    }
    let mut it = t.splitn(3, '/');
    let m: i64 = it.next()?.trim().parse().ok()?;
    let d: i64 = it.next()?.trim().parse().ok()?;
    let y: i64 = it.next()?.trim().parse().ok()?;
    let iso = format!("{y:04}-{m:02}-{d:02}");
    // A day that does not exist (Feb 30) comes back as another date: refuse it.
    let n = day_number(&iso)?;
    (from_day_number(n) == iso).then_some(iso)
}

// ---- the summary ----------------------------------------------------------------------------------

/// Problems and decisions show their items; recommendations and what was done are quieter.
pub fn is_quiet(level: &str) -> bool {
    level == "recommended" || level == "done"
}

/// The line above the types when nothing counts (`clearLine`).
pub fn clear_line(summary: &Summary) -> Option<&'static str> {
    if summary.counted > 0 {
        return None;
    }
    let open = summary
        .types
        .iter()
        .any(|t| !is_quiet(&t.level) && t.count > 0);
    Some(if open {
        "Nothing new needs a decision."
    } else {
        "All clear."
    })
}

/// "1 problem", "3 to decide" (`levelCount`).
pub fn level_count(key: &str, title: &str, counted: u32) -> String {
    if key == "problem" {
        return format!("{counted} problem{}", if counted == 1 { "" } else { "s" });
    }
    format!("{counted} {}", title.to_lowercase())
}

/// What Dismiss all asks on the two Recommendations types the server dismisses whole.
pub fn dismiss_all_prompt(key: &str, n: u32) -> Option<String> {
    let (one, many, yours_one, yours_many) = match key {
        "recommended_schedules" => (
            "recommended scheduled transaction",
            "recommended scheduled transactions",
            "you can still add it yourself",
            "you can still add any of them yourself",
        ),
        "category_rules" => (
            "category rule recommendation",
            "category rule recommendations",
            "you can still create that rule yourself",
            "you can still create any of those rules yourself",
        ),
        _ => return None,
    };
    Some(if n == 1 {
        format!("Dismiss 1 {one}? Purser won't suggest it again; {yours_one}.")
    } else {
        format!("Dismiss all {n} {many}? Purser won't suggest them again; {yours_many}.")
    })
}

// ---- late bills and unmatched entries ------------------------------------------------------------

/// A row's name: its description, else its payee.
pub fn bill_name(b: &Bill, entry: bool) -> String {
    b.description
        .clone()
        .filter(|s| !s.is_empty())
        .or_else(|| b.payee.clone().filter(|s| !s.is_empty()))
        .unwrap_or_else(|| if entry { "Entry" } else { "Expected payment" }.into())
}

pub fn flow_of(b: &Bill) -> &str {
    b.flow.as_deref().unwrap_or("payment")
}

/// An occurrence of a repeating schedule: skipped, and its schedule edited.
pub fn is_recurring(b: &Bill) -> bool {
    b.schedule_id.is_some() && b.one_time != Some(true)
}

pub fn find_label(flow: &str, entry: bool) -> &'static str {
    if entry {
        return "Find transaction";
    }
    match flow {
        "income" => "Find deposit",
        "transfer" => "Find transfer",
        _ => "Find payment",
    }
}

pub fn settle_label(flow: &str) -> &'static str {
    match flow {
        "income" => "Mark received",
        "transfer" => "Record transfer",
        _ => "Mark paid",
    }
}

pub fn link_label(flow: &str, entry: bool) -> &'static str {
    if entry {
        return "Link this transaction";
    }
    match flow {
        "income" => "Link this deposit",
        "transfer" => "Link this transfer",
        _ => "Link this payment",
    }
}

pub const CHANGE_DATE: &str = "Change expected date";
pub const SKIP: &str = "Skip this payment";
pub const CANCEL: &str = "Cancel planned payment";
pub const REMIND: &str = "Remind me tomorrow";

pub fn days_ago(n: i64) -> String {
    format!("{} ago", plural(n, "day", "days"))
}

/// "$84.25 · expected Dec 1, 2026 · 12 days ago" (an estimate says so).
pub fn bill_facts(b: &Bill, entry: bool) -> String {
    let amount = money(b.amount.as_deref());
    let amount = if b.amount_estimated == Some(true) {
        format!("about {amount}")
    } else {
        amount
    };
    let when = format!(
        "{} {}",
        if entry { "dated" } else { "expected" },
        date(&b.date)
    );
    format!("{amount} · {when} · {}", days_ago(b.aging_days))
}

/// What settled a row that was no longer open (`settledText`).
pub fn settled_text(name: &str, found: Option<&Resolution>) -> String {
    let tail = " Nothing was changed.";
    let Some(found) = found else {
        return format!("{name} changed since this page loaded.{tail}");
    };
    match found.kind.as_str() {
        "matched" => {
            let what = found
                .payee
                .clone()
                .filter(|s| !s.is_empty())
                .or_else(|| found.description.clone().filter(|s| !s.is_empty()))
                .unwrap_or_else(|| "a bank transaction".into());
            let facts: Vec<String> = [
                found.amount.as_deref().map(|a| money(Some(a))),
                found.date.as_deref().map(date),
            ]
            .into_iter()
            .flatten()
            .collect();
            let facts = if facts.is_empty() {
                String::new()
            } else {
                format!(" ({})", facts.join(", "))
            };
            let auto = if found.auto == Some(true) {
                " automatically"
            } else {
                ""
            };
            format!("{name} was already matched to {what}{facts}{auto}.{tail}")
        }
        "posted" => {
            let facts: Vec<String> = [
                found.amount.as_deref().map(|a| money(Some(a))),
                found.date.as_deref().map(|d| format!("on {}", date(d))),
            ]
            .into_iter()
            .flatten()
            .collect();
            let facts = if facts.is_empty() {
                String::new()
            } else {
                format!(": {}", facts.join(" "))
            };
            format!("{name} was already recorded as paid{facts}.{tail}")
        }
        "skipped" => format!("{name} was already skipped.{tail}"),
        "cancelled" => format!("{name} was already cancelled.{tail}"),
        "removed" => format!("{name}: its schedule changed and no longer plans it.{tail}"),
        _ => format!("{name} changed since this page loaded.{tail}"),
    }
}

/// "2 days later", "3 days earlier", "same day".
pub fn days_apart_text(days: i64) -> String {
    if days == 0 {
        return "same day".into();
    }
    format!(
        "{} {}",
        plural(days.abs(), "day", "days"),
        if days > 0 { "later" } else { "earlier" }
    )
}

/// "same amount", or the signed difference (bank minus expected).
pub fn amount_difference_text(difference: &str) -> String {
    if dec(difference).is_none_or(|d| d.is_zero()) {
        "same amount".into()
    } else {
        format!("differs by {}", money_signed(difference))
    }
}

/// "Bank transactions within 30 days of Nov 10, 2026".
pub fn reach_text(days: i64, on: &str) -> String {
    if days == 0 {
        format!("Bank transactions dated {}", date(on))
    } else {
        format!(
            "Bank transactions within {} of {}",
            plural(days, "day", "days"),
            date(on)
        )
    }
}

/// A decimal string's magnitude as a person types it: "-80.0000" → "80.00".
pub fn magnitude(value: Option<&str>) -> String {
    let Some(d) = value.and_then(dec) else {
        return String::new();
    };
    let d = d.abs().normalize();
    let s = d.to_string();
    match s.split_once('.') {
        Some((i, f)) if f.len() >= 2 => format!("{i}.{f}"),
        Some((i, f)) => format!("{i}.{f:0<2}"),
        None => format!("{s}.00"),
    }
}

/// A typed amount the settle panel accepts: digits with up to four decimals, not zero.
pub fn typed_amount(text: &str) -> Option<String> {
    let t = text.trim();
    let (int, frac) = t.split_once('.').unwrap_or((t, ""));
    let ok = !int.is_empty()
        && int.bytes().all(|b| b.is_ascii_digit())
        && frac.len() <= 4
        && frac.bytes().all(|b| b.is_ascii_digit())
        && !(t.contains('.') && frac.is_empty());
    let d = dec(t)?;
    (ok && !d.is_zero()).then(|| t.to_string())
}

/// What a done action says (`doneText`).
pub fn done_text(kind: &str, name: &str, recurring: bool, extra: &str) -> String {
    match kind {
        "link" => format!("{name} is linked to its bank transaction."),
        "settle" => format!("{name} is recorded: {extra}."),
        "reschedule" => format!("{name} is now expected {}.", date(extra)),
        "skip" if recurring => format!("{name} is skipped."),
        "skip" => format!("{name} is cancelled."),
        "remind" => format!("You will see {name} again tomorrow ({}).", date(extra)),
        _ => format!("{name}: done."),
    }
}

// ---- suggestion cards -------------------------------------------------------------------------------

pub fn source_label(source: &str) -> String {
    match source {
        "account_added" => "new account".into(),
        "confirm" => "your confirm".into(),
        "mark" => "your mark".into(),
        s => s.into(),
    }
}

/// "Pattern strength 82/100" from a decimal confidence ("0.82").
pub fn pattern_strength(confidence: &str) -> Option<String> {
    let d = dec(confidence)? * Decimal::from(100);
    Some(format!("Pattern strength {}/100", d.round()))
}

/// How far a match card's bank row is from what was scheduled (`matchDifference`): "$587.13
/// less (55%) · 1 day early", and whether it is a quarter of the amount or more.
pub fn match_difference(
    expected_amount: &str,
    posted_amount: &str,
    expected_date: &str,
    posted_date: &str,
) -> (String, bool) {
    let (e, p) = (
        dec(expected_amount).unwrap_or_default().abs(),
        dec(posted_amount).unwrap_or_default().abs(),
    );
    let more = p - e;
    let percent = if e.is_zero() {
        None
    } else {
        Some((more.abs() * Decimal::from(100) / e).round())
    };
    let large = percent.is_some_and(|p| p >= Decimal::from(25));
    let amount = if more.is_zero() {
        "Same amount".to_string()
    } else {
        let pct = percent
            .filter(|p| *p >= Decimal::from(10))
            .map(|p| format!(" ({p}%)"))
            .unwrap_or_default();
        format!(
            "{} {}{pct}",
            money(Some(&dec_string(more.abs()))),
            if more > Decimal::ZERO { "more" } else { "less" }
        )
    };
    let days = days_between(expected_date, posted_date);
    let when = if days == 0 {
        String::new()
    } else {
        format!(
            " · {} {}",
            plural(days.abs(), "day", "days"),
            if days < 0 { "early" } else { "late" }
        )
    };
    (amount + &when, large)
}

/// Why the matcher asked instead of confirming, when it changes what to check.
pub fn match_reason(reason: &str) -> Option<&'static str> {
    Some(match reason {
        "ambiguous" => "Another bank transaction looks just as likely.",
        "payee" => "The bank's description doesn't match the payee.",
        "price_changed" => "The amount changed: the bank posted a different amount than expected.",
        "recommend" => {
            "A certain match. Waiting for your approval because matching is set to Recommend."
        }
        _ => return None,
    })
}

/// A bulk confirm takes only match cards nothing argues against.
pub fn confirmable_in_bulk(reason: Option<&str>, large: bool) -> bool {
    let argues = reason.is_some_and(|r| r != "recommend" && match_reason(r).is_some());
    !argues && !large
}

/// "Would link 4 transfers now", or that nothing would yet.
pub fn rule_count_line(count: u64, verb: &str, noun: &str) -> String {
    if count == 0 {
        format!("Nothing to {verb} now; the rule would {verb} the next one")
    } else {
        format!(
            "Would {verb} {} now",
            plural(count as i64, noun, &format!("{noun}s"))
        )
    }
}

/// "Rule … sends rows to …, which is closed: reopen the account or change the rule."
pub fn closed_target_message(predicate: &str, action: &str) -> String {
    let target = action
        .trim_start_matches("-> ")
        .trim_start_matches('[')
        .trim_end_matches(']');
    format!(
        "Rule {predicate} sends rows to {target}, which is closed: reopen the account or change the rule."
    )
}

/// One account's count, in words, for a review type.
pub fn review_count(key: &str, n: u32) -> String {
    if key == "uncategorized" {
        format!("{n} with no category")
    } else {
        plural(
            i64::from(n),
            "reconciliation adjustment",
            "reconciliation adjustments",
        )
    }
}

/// "2 days before the bank transaction", "the same day as the bank transaction".
pub fn days_from_row(days: i64) -> String {
    if days == 0 {
        return "the same day as the bank transaction".into();
    }
    format!(
        "{} {} the bank transaction",
        plural(days.abs(), "day", "days"),
        if days < 0 { "before" } else { "after" }
    )
}

/// Why "Link these automatically" is checked.
pub fn repeat_reason(linked_before: u32, would_link: u32) -> Option<String> {
    let mut parts = Vec::new();
    if linked_before > 0 {
        parts.push(format!(
            "You've linked this {}",
            plural(i64::from(linked_before) + 1, "time", "times")
        ));
    }
    if would_link > 0 {
        parts.push(format!(
            "it would link {} now",
            plural(i64::from(would_link), "more pair", "more pairs")
        ));
    }
    let text = parts.join("; ");
    let mut chars = text.chars();
    let first = chars.next()?;
    Some(format!("{}{}.", first.to_uppercase(), chars.as_str()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// §17.4 "Values": a headline's amounts and dates are written as every other value.
    #[test]
    fn a_headline_reads_its_amounts_and_dates_in_words() {
        assert_eq!(
            headline("Spotify: monthly -11.99 on Example Card with Spotify"),
            "Spotify: monthly -$11.99 on Example Card with Spotify"
        );
        assert_eq!(
            headline("Payroll: every 2 weeks \u{2248} 2400.00 on Checking with Payroll"),
            "Payroll: every 2 weeks \u{2248} $2,400.00 on Checking with Payroll"
        );
        assert_eq!(
            headline("Power: monthly \u{2248} \u{2212}95.00 on Checking with Power"),
            "Power: monthly \u{2248} -$95.00 on Checking with Power"
        );
        assert_eq!(
            headline(
                "Link 400.00 from Checking (2026-12-16) to Savings (2026-12-17) as one transfer"
            ),
            "Link $400.00 from Checking (Dec 16, 2026) to Savings (Dec 17, 2026) as one transfer"
        );
        // Words that only look like numbers stay as they are.
        assert_eq!(
            headline("Store 24.7: 3 lines, v2.10.1"),
            "Store 24.7: 3 lines, v2.10.1"
        );
    }

    #[test]
    fn dates_round_trip_and_count() {
        assert_eq!(add_days("2026-12-13", 1), "2026-12-14");
        assert_eq!(add_days("2026-12-31", 1), "2027-01-01");
        assert_eq!(add_days("2028-02-28", 1), "2028-02-29");
        assert_eq!(add_days("2026-03-01", -1), "2026-02-28");
        assert_eq!(days_between("2026-11-30", "2026-12-02"), 2);
        assert_eq!(date("2026-12-13"), "Dec 13, 2026");
        assert_eq!(
            parse_typed_date("12/24/2026").as_deref(),
            Some("2026-12-24")
        );
        assert_eq!(
            parse_typed_date("2026-12-24").as_deref(),
            Some("2026-12-24")
        );
        assert_eq!(parse_typed_date("2/30/2026"), None);
    }

    #[test]
    fn match_difference_reads_like_the_web() {
        assert_eq!(
            match_difference("-1060.00", "-472.87", "2026-12-01", "2026-11-30"),
            ("$587.13 less (55%) · 1 day early".into(), true)
        );
        assert_eq!(
            match_difference("-15.99", "-15.99", "2026-12-01", "2026-12-01"),
            ("Same amount".into(), false)
        );
        assert_eq!(
            match_difference("-100.00", "-105.00", "2026-12-01", "2026-12-04"),
            ("$5.00 more · 3 days late".into(), false)
        );
    }

    #[test]
    fn amounts() {
        assert_eq!(magnitude(Some("-80.0000")), "80.00");
        assert_eq!(magnitude(Some("84.255")), "84.255");
        assert_eq!(typed_amount("84.25").as_deref(), Some("84.25"));
        assert_eq!(typed_amount("0"), None);
        assert_eq!(typed_amount("8.4.2"), None);
        assert_eq!(typed_amount("84."), None);
        assert_eq!(amount_difference_text("0.0000"), "same amount");
        assert_eq!(amount_difference_text("-3.00"), "differs by -$3.00");
        assert_eq!(amount_difference_text("3"), "differs by +$3.00");
        assert_eq!(
            pattern_strength("0.824").as_deref(),
            Some("Pattern strength 82/100")
        );
    }

    #[test]
    fn settled_and_done() {
        let r = Resolution {
            kind: "matched".into(),
            amount: Some("-84.25".into()),
            date: Some("2026-12-02".into()),
            payee: Some("Lucerne Utilities".into()),
            auto: Some(true),
            ..Default::default()
        };
        assert_eq!(
            settled_text("Electric bill", Some(&r)),
            "Electric bill was already matched to Lucerne Utilities (-$84.25, Dec 2, 2026) \
             automatically. Nothing was changed."
        );
        assert_eq!(
            settled_text("Rent", None),
            "Rent changed since this page loaded. Nothing was changed."
        );
        assert_eq!(
            done_text("remind", "Rent", true, "2026-12-14"),
            "You will see Rent again tomorrow (Dec 14, 2026)."
        );
        assert_eq!(done_text("skip", "Gym", false, ""), "Gym is cancelled.");
    }

    #[test]
    fn summary_words() {
        assert_eq!(level_count("problem", "Problems", 1), "1 problem");
        assert_eq!(level_count("decide", "To decide", 3), "3 to decide");
        assert_eq!(
            dismiss_all_prompt("category_rules", 2).unwrap(),
            "Dismiss all 2 category rule recommendations? Purser won't suggest them again; \
             you can still create any of those rules yourself."
        );
        assert!(dismiss_all_prompt("late_bills", 2).is_none());
        assert_eq!(days_apart_text(-3), "3 days earlier");
        assert_eq!(days_from_row(0), "the same day as the bank transaction");
        assert_eq!(
            closed_target_message("payee = Contoso", "-> [Old Savings]"),
            "Rule payee = Contoso sends rows to Old Savings, which is closed: reopen the account \
             or change the rule."
        );
        assert_eq!(
            repeat_reason(0, 1).unwrap(),
            "It would link 1 more pair now."
        );
        assert_eq!(
            repeat_reason(1, 2).unwrap(),
            "You've linked this 2 times; it would link 2 more pairs now."
        );
    }
}
