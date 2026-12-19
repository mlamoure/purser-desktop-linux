//! Calendar days as the web app shows them (`lib/dates.ts`): "Nov 17, 2026", "—" for none. A
//! day is formatted from its own digits and never passes through a clock or a time zone.

/// `2026-11-17` → `Nov 17, 2026`; `None` or "" → "—"; anything else as it is.
pub fn format_date(day: Option<&str>) -> String {
    match day {
        None | Some("") => "—".into(),
        Some(d) if is_day(d) => crate::data::date_words(d, true).unwrap_or_else(|| d.to_string()),
        Some(d) => d.to_string(),
    }
}

/// `YYYY-MM-DD`.
pub fn is_day(d: &str) -> bool {
    let b = d.as_bytes();
    b.len() == 10
        && b[4] == b'-'
        && b[7] == b'-'
        && b.iter()
            .enumerate()
            .all(|(i, c)| i == 4 || i == 7 || c.is_ascii_digit())
}

/// Days since 1970-01-01 → (year, month, day) (Howard Hinnant's civil-from-days).
pub fn civil(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

/// (year, month, day) → days since 1970-01-01.
pub fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let m = i64::from(m);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + i64::from(d) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

pub fn iso(days: i64) -> String {
    let (y, m, d) = civil(days);
    format!("{y:04}-{m:02}-{d:02}")
}

pub fn parse(day: &str) -> Option<i64> {
    if !is_day(day) {
        return None;
    }
    let y = day[..4].parse().ok()?;
    let m = day[5..7].parse().ok()?;
    let d = day[8..10].parse().ok()?;
    Some(days_from_civil(y, m, d))
}

/// Today (UTC), as the web form's default dates are.
pub fn today() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    iso(secs.div_euclid(86_400))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn days_round_trip_and_format() {
        for d in ["1970-01-01", "2026-02-28", "2028-02-29", "2026-12-31"] {
            assert_eq!(iso(parse(d).unwrap()), d);
        }
        assert_eq!(format_date(Some("2026-11-17")), "Nov 17, 2026");
        assert_eq!(format_date(None), "—");
        assert_eq!(format_date(Some("soon")), "soon");
        assert!(is_day(&today()));
    }
}
