//! Cadence helpers for scheduled transactions: the form's picker shapes as RRULEs, and the words
//! the table shows. A line-for-line port of the web app's `pages/schedules/cadence.ts`, so every
//! client says "monthly on the 15th, until Dec 31, 2026" the same way.

use super::dates::format_date;

pub const WEEKDAYS: [(&str, &str); 7] = [
    ("MO", "Monday"),
    ("TU", "Tuesday"),
    ("WE", "Wednesday"),
    ("TH", "Thursday"),
    ("FR", "Friday"),
    ("SA", "Saturday"),
    ("SU", "Sunday"),
];

const MONTH_NAMES: [&str; 12] = [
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

/// The picker's cadences, in the web form's order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cadence {
    Once,
    Weekly,
    Biweekly,
    Semimonthly,
    Monthly,
    Quarterly,
    Yearly,
    Custom,
}

impl Cadence {
    pub const ALL: [Cadence; 8] = [
        Cadence::Once,
        Cadence::Weekly,
        Cadence::Biweekly,
        Cadence::Semimonthly,
        Cadence::Monthly,
        Cadence::Quarterly,
        Cadence::Yearly,
        Cadence::Custom,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Cadence::Once => "once",
            Cadence::Weekly => "weekly",
            Cadence::Biweekly => "biweekly",
            Cadence::Semimonthly => "semimonthly",
            Cadence::Monthly => "monthly",
            Cadence::Quarterly => "quarterly",
            Cadence::Yearly => "yearly",
            Cadence::Custom => "custom",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Cadence::Once => "Once",
            Cadence::Weekly => "Weekly",
            Cadence::Biweekly => "Every 2 weeks",
            Cadence::Semimonthly => "Twice a month",
            Cadence::Monthly => "Monthly",
            Cadence::Quarterly => "Every 3 months",
            Cadence::Yearly => "Yearly",
            Cadence::Custom => "Custom rule (advanced)",
        }
    }

    pub fn from_key(k: &str) -> Option<Cadence> {
        Cadence::ALL.into_iter().find(|c| c.key() == k)
    }
}

/// A one-time schedule's rule: the server stores it for `once: true`, and any COUNT=1 rule reads
/// as once.
pub const ONCE_RRULE: &str = "FREQ=DAILY;COUNT=1";

/// The picker's state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Picker {
    pub cadence: Cadence,
    pub weekday: String,
    pub day: i64,
    pub day2: i64,
    pub month: i64,
    pub custom: String,
}

/// Picker state → RRULE. The picker covers the shapes detection proposes; anything else is a
/// raw RRULE.
pub fn build_rrule(c: &Picker) -> String {
    let day = c.day.clamp(1, 28);
    let day2 = c.day2.clamp(1, 28);
    match c.cadence {
        Cadence::Once => ONCE_RRULE.into(),
        Cadence::Weekly => format!("FREQ=WEEKLY;BYDAY={}", c.weekday),
        Cadence::Biweekly => format!("FREQ=WEEKLY;INTERVAL=2;BYDAY={}", c.weekday),
        Cadence::Semimonthly => format!(
            "FREQ=MONTHLY;BYMONTHDAY={},{}",
            day.min(day2),
            day.max(day2)
        ),
        Cadence::Monthly => format!("FREQ=MONTHLY;BYMONTHDAY={day}"),
        Cadence::Quarterly => format!("FREQ=MONTHLY;INTERVAL=3;BYMONTHDAY={day}"),
        Cadence::Yearly => format!("FREQ=YEARLY;BYMONTH={};BYMONTHDAY={day}", c.month),
        Cadence::Custom => c.custom.trim().to_string(),
    }
}

fn is_extra(line: &str) -> bool {
    let up = line.to_ascii_uppercase();
    ["EXDATE", "RDATE", "EXRULE", "DTSTART"]
        .iter()
        .any(|p| up.starts_with(&format!("{p};")) || up.starts_with(&format!("{p}:")))
}

/// A rule's RRULE line and its other lines (EXDATE, RDATE), split on whitespace as the server's
/// parser splits them.
pub fn rule_lines(rrule: &str) -> (String, Vec<String>) {
    let lines: Vec<&str> = rrule.split_whitespace().collect();
    match lines.iter().position(|l| !is_extra(l)) {
        None => (String::new(), lines.iter().map(|s| s.to_string()).collect()),
        Some(at) => (
            lines[at].to_string(),
            lines
                .iter()
                .enumerate()
                .filter(|(i, _)| *i != at)
                .map(|(_, s)| s.to_string())
                .collect(),
        ),
    }
}

/// The rule's parameters, keys upper-cased, in their order.
pub fn rrule_params(rrule: &str) -> Vec<(String, String)> {
    let (rule, _) = rule_lines(rrule);
    let rule = if rule.len() >= 6 && rule[..6].eq_ignore_ascii_case("RRULE:") {
        rule[6..].to_string()
    } else {
        rule
    };
    let mut out: Vec<(String, String)> = Vec::new();
    for part in rule.split(';') {
        let mut kv = part.splitn(2, '=');
        let (Some(k), Some(v)) = (kv.next(), kv.next()) else {
            continue;
        };
        let v = v.split('=').next().unwrap_or("").trim();
        if k.is_empty() || v.is_empty() {
            continue;
        }
        let k = k.to_ascii_uppercase();
        if let Some(e) = out.iter_mut().find(|(ek, _)| *ek == k) {
            e.1 = v.to_string();
        } else {
            out.push((k, v.to_string()));
        }
    }
    out
}

pub fn param<'a>(p: &'a [(String, String)], key: &str) -> Option<&'a str> {
    p.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
}

/// The parameters the picker writes: everything but the end (UNTIL, COUNT).
pub fn picker_params(rrule: &str) -> Vec<(String, String)> {
    rrule_params(rrule)
        .into_iter()
        .filter(|(k, _)| k != "UNTIL" && k != "COUNT")
        .collect()
}

/// A rule the picker built, carrying every part of the previous rule the picker does not edit:
/// its UNTIL or COUNT and its EXDATE/RDATE lines.
pub fn carry_rule_extras(next: &str, previous: &str) -> String {
    let old = rrule_params(previous);
    let mut head = next.to_string();
    for k in ["UNTIL", "COUNT"] {
        if let Some(v) = param(&old, k)
            && !(k == "COUNT" && v == "1")
        {
            head.push_str(&format!(";{k}={v}"));
        }
    }
    let (_, extra) = rule_lines(previous);
    std::iter::once(head)
        .chain(extra)
        .collect::<Vec<_>>()
        .join("\n")
}

/// The rule's end as a calendar day (YYYY-MM-DD): its UNTIL's date; `None` without one.
pub fn rule_until(rrule: &str) -> Option<String> {
    let p = rrule_params(rrule);
    let u = param(&p, "UNTIL")?;
    let d = u.get(..8)?;
    d.bytes()
        .all(|b| b.is_ascii_digit())
        .then(|| format!("{}-{}-{}", &d[..4], &d[4..6], &d[6..8]))
}

/// The rule ending on `day` (YYYY-MM-DD), as the server's `ends_on` writes it: UNTIL set or
/// replaced, a COUNT replaced; `None` removes the UNTIL.
pub fn with_until(rrule: &str, day: Option<&str>) -> String {
    let (rule, extra) = rule_lines(rrule);
    let drop: &[&str] = if day.is_some() {
        &["UNTIL", "COUNT"]
    } else {
        &["UNTIL"]
    };
    let mut parts: Vec<String> = rule
        .split(';')
        .filter(|p| {
            !p.is_empty()
                && !drop.contains(
                    &p.split('=')
                        .next()
                        .unwrap_or("")
                        .to_ascii_uppercase()
                        .as_str(),
                )
        })
        .map(String::from)
        .collect();
    if let Some(d) = day {
        parts.push(format!("UNTIL={}", d.replace('-', "")));
    }
    std::iter::once(parts.join(";"))
        .chain(extra)
        .collect::<Vec<_>>()
        .join("\n")
}

/// The cadence for the table: "monthly on the 15th"-style words, the end ("until Dec 31,
/// 2026") and a one-time schedule's day ("once on Jan 2, 2027"). Never the raw RRULE.
pub fn cadence_label(rrule: &str, dtstart: Option<&str>) -> String {
    let p = rrule_params(rrule);
    if param(&p, "COUNT") == Some("1") {
        return match dtstart {
            Some(d) => format!("once on {}", format_date(Some(d))),
            None => "once".into(),
        };
    }
    let label = repeat_label(rrule, &p);
    match rule_until(rrule) {
        Some(u) => format!("{label}, until {}", format_date(Some(&u))),
        None => label,
    }
}

fn repeat_label(rrule: &str, p: &[(String, String)]) -> String {
    let interval: i64 = param(p, "INTERVAL")
        .and_then(|v| v.parse().ok())
        .unwrap_or(1);
    let days = param(p, "BYMONTHDAY")
        .map(|d| {
            format!(
                " on the {}",
                d.split(',')
                    .map(|x| if x == "-1" { "last day" } else { x })
                    .collect::<Vec<_>>()
                    .join(" & ")
            )
        })
        .unwrap_or_default();
    let weekday = param(p, "BYDAY")
        .map(|d| {
            let name = WEEKDAYS
                .iter()
                .find(|(k, _)| *k == d)
                .map(|(_, n)| *n)
                .unwrap_or(d);
            format!(" on {name}")
        })
        .unwrap_or_default();
    match param(p, "FREQ") {
        Some("WEEKLY") => {
            let base = match interval {
                1 => "weekly".to_string(),
                2 => "every 2 weeks".into(),
                n => format!("every {n} weeks"),
            };
            base + &weekday
        }
        Some("MONTHLY") => {
            if interval == 1 {
                let semi = param(p, "BYMONTHDAY").is_some_and(|d| d.contains(','));
                format!("{}{days}", if semi { "semi-monthly" } else { "monthly" })
            } else {
                format!("every {interval} months{days}")
            }
        }
        Some("YEARLY") => {
            let month = param(p, "BYMONTH")
                .map(|m| {
                    let name = m
                        .parse::<usize>()
                        .ok()
                        .and_then(|n| n.checked_sub(1))
                        .and_then(|i| MONTH_NAMES.get(i))
                        .map(|s| s.to_string())
                        .unwrap_or_else(|| format!("month {m}"));
                    format!(" in {name}")
                })
                .unwrap_or_default();
            let ex = if rrule.to_ascii_uppercase().contains("EXDATE") {
                " (with exclusions)"
            } else {
                ""
            };
            format!("yearly{month}{days}{ex}")
        }
        Some("DAILY") => {
            if interval == 1 {
                "daily".into()
            } else {
                format!("every {interval} days")
            }
        }
        _ => "custom schedule".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picker(c: Cadence) -> Picker {
        Picker {
            cadence: c,
            weekday: "FR".into(),
            day: 15,
            day2: 1,
            month: 3,
            custom: " FREQ=DAILY;INTERVAL=4 ".into(),
        }
    }

    #[test]
    fn the_picker_writes_the_web_rules() {
        assert_eq!(build_rrule(&picker(Cadence::Once)), ONCE_RRULE);
        assert_eq!(
            build_rrule(&picker(Cadence::Biweekly)),
            "FREQ=WEEKLY;INTERVAL=2;BYDAY=FR"
        );
        assert_eq!(
            build_rrule(&picker(Cadence::Semimonthly)),
            "FREQ=MONTHLY;BYMONTHDAY=1,15"
        );
        assert_eq!(
            build_rrule(&picker(Cadence::Yearly)),
            "FREQ=YEARLY;BYMONTH=3;BYMONTHDAY=15"
        );
        assert_eq!(
            build_rrule(&picker(Cadence::Custom)),
            "FREQ=DAILY;INTERVAL=4"
        );
        let mut p = picker(Cadence::Monthly);
        p.day = 31;
        assert_eq!(build_rrule(&p), "FREQ=MONTHLY;BYMONTHDAY=28");
    }

    #[test]
    fn labels_match_the_web() {
        assert_eq!(
            cadence_label("FREQ=MONTHLY;BYMONTHDAY=15", None),
            "monthly on the 15"
        );
        assert_eq!(
            cadence_label("FREQ=MONTHLY;BYMONTHDAY=-1", None),
            "monthly on the last day"
        );
        assert_eq!(
            cadence_label("FREQ=MONTHLY;BYMONTHDAY=1,15", None),
            "semi-monthly on the 1 & 15"
        );
        assert_eq!(
            cadence_label("FREQ=WEEKLY;INTERVAL=2;BYDAY=FR", None),
            "every 2 weeks on Friday"
        );
        assert_eq!(
            cadence_label("FREQ=DAILY;COUNT=1", Some("2027-01-02")),
            "once on Jan 2, 2027"
        );
        assert_eq!(
            cadence_label("FREQ=MONTHLY;BYMONTHDAY=5;UNTIL=20261231", None),
            "monthly on the 5, until Dec 31, 2026"
        );
        assert_eq!(
            cadence_label("FREQ=YEARLY;BYMONTH=4;BYMONTHDAY=1\nEXDATE:20270401", None),
            "yearly in April on the 1 (with exclusions)"
        );
        assert_eq!(cadence_label("FREQ=HOURLY", None), "custom schedule");
    }

    #[test]
    fn the_end_and_extra_lines_are_kept() {
        assert_eq!(
            carry_rule_extras(
                "FREQ=MONTHLY;BYMONTHDAY=3",
                "FREQ=MONTHLY;BYMONTHDAY=1;UNTIL=20270101\nEXDATE:20261201"
            ),
            "FREQ=MONTHLY;BYMONTHDAY=3;UNTIL=20270101\nEXDATE:20261201"
        );
        assert_eq!(
            carry_rule_extras("FREQ=MONTHLY;BYMONTHDAY=3", ONCE_RRULE),
            "FREQ=MONTHLY;BYMONTHDAY=3"
        );
        assert_eq!(
            rule_until("FREQ=MONTHLY;UNTIL=20270115T000000Z").as_deref(),
            Some("2027-01-15")
        );
        assert_eq!(
            with_until("FREQ=MONTHLY;COUNT=4", Some("2027-02-01")),
            "FREQ=MONTHLY;UNTIL=20270201"
        );
        assert_eq!(
            with_until("FREQ=MONTHLY;UNTIL=20270201\nEXDATE:20261201", None),
            "FREQ=MONTHLY\nEXDATE:20261201"
        );
    }
}
