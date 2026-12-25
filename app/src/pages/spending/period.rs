//! Inclusive ledger-day windows, independent of the workstation time zone.
use chrono::{Datelike, Days, Months, NaiveDate as Date};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Period {
    Month,
    Last,
    Quarter,
    Year,
    Twelve,
    Custom(Date, Date),
}
pub const PRESETS: [(Period, &str); 5] = [
    (Period::Month, "This month"),
    (Period::Last, "Last month"),
    (Period::Quarter, "This quarter"),
    (Period::Year, "This year"),
    (Period::Twelve, "Last 12 months"),
];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Range {
    pub start: Date,
    pub end: Date,
    pub previous_start: Date,
    pub previous_end: Date,
}

pub fn month_start(d: Date) -> Date {
    d.with_day(1).expect("month has a first day")
}
fn last(d: Date) -> Date {
    (month_start(d) + Months::new(1))
        .pred_opt()
        .expect("last day")
}
impl Period {
    pub fn month(d: Date, today: Date) -> Self {
        if month_start(d) == month_start(today) {
            Self::Month
        } else {
            Self::Custom(month_start(d), last(d))
        }
    }
    pub fn custom(start: &str, end: &str) -> Option<Self> {
        let a = start.trim().parse::<Date>().ok()?;
        let b = end.trim().parse::<Date>().ok()?;
        (a <= b && a.year() >= 1 && b.year() <= 9999).then_some(Self::Custom(a, b))
    }
    pub fn range(self, today: Date) -> Option<Range> {
        let first = month_start(today);
        let (start, end, n) = match self {
            Self::Month => (first, today, 1),
            Self::Last => (first - Months::new(1), first.pred_opt()?, 1),
            Self::Quarter => (first - Months::new(today.month0() % 3), today, 3),
            Self::Year => (first.with_month(1)?, today, 12),
            Self::Twelve => (first - Months::new(11), today, 12),
            Self::Custom(a, b) => {
                if a.day() != 1 || b != last(b) {
                    let previous_start =
                        a.checked_sub_days(Days::new((b - a).num_days() as u64 + 1))?;
                    return (previous_start.year() > 0).then_some(Range {
                        start: a,
                        end: b,
                        previous_start,
                        previous_end: a.pred_opt()?,
                    });
                }
                (
                    a,
                    b,
                    (b.year() - a.year()) as u32 * 12 + b.month() + 1 - a.month(),
                )
            }
        };
        let previous_start = start.checked_sub_months(Months::new(n))?;
        let prior = end.checked_sub_months(Months::new(n))?;
        let previous_end = if last(end) == end { last(prior) } else { prior };
        (previous_start.year() > 0).then_some(Range {
            start,
            end,
            previous_start,
            previous_end,
        })
    }
}
impl Range {
    /// The period `[` (back) or `]` (forward) steps to (L75): a period that starts on the first of
    /// a month moves by its whole months (This month back is all of last month); any other range
    /// by its own number of days. Forward stops at `today`, and a step that lands on a preset is
    /// that preset, so its segment shows chosen. `None` past today.
    pub fn step(self, forward: bool, today: Date) -> Option<Period> {
        let (start, end) =
            if self.start.day() == 1 && (self.end == last(self.end) || self.end == today) {
                let n = (self.end.year() - self.start.year()) as u32 * 12 + self.end.month() + 1
                    - self.start.month();
                let start = if forward {
                    self.start.checked_add_months(Months::new(n))?
                } else {
                    self.start.checked_sub_months(Months::new(n))?
                };
                (start, last(start + Months::new(n - 1)))
            } else {
                let len = Days::new((self.end - self.start).num_days() as u64 + 1);
                if forward {
                    (
                        self.start.checked_add_days(len)?,
                        self.end.checked_add_days(len)?,
                    )
                } else {
                    (
                        self.start.checked_sub_days(len)?,
                        self.end.checked_sub_days(len)?,
                    )
                }
            };
        if start > today || start.year() < 1 {
            return None;
        }
        let end = end.min(today);
        let preset = PRESETS.iter().map(|(p, _)| *p).find(|p| {
            p.range(today)
                .is_some_and(|r| r.start == start && r.end == end)
        });
        Some(preset.unwrap_or(Period::Custom(start, end)))
    }

    pub fn months(self) -> Vec<Date> {
        let end = month_start(self.end);
        let mut d = month_start(self.start)
            .min(end - Months::new(11))
            .max(end - Months::new(199));
        let mut dates = vec![];
        while d <= end {
            dates.push(d);
            d = d + Months::new(1);
        }
        dates
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn date(s: &str) -> Date {
        s.parse().unwrap()
    }
    #[test]
    fn steps_by_whole_months_or_by_days() {
        let today = date("2026-12-24");
        let this = Period::Month.range(today).unwrap();
        assert_eq!(this.step(true, today), None);
        assert_eq!(this.step(false, today), Some(Period::Last));
        let last = Period::Last.range(today).unwrap();
        assert_eq!(last.step(true, today), Some(Period::Month));
        assert_eq!(
            last.step(false, today),
            Some(Period::Custom(date("2026-10-01"), date("2026-10-31")))
        );
        let year = Period::Year.range(today).unwrap();
        assert_eq!(
            year.step(false, today),
            Some(Period::Custom(date("2025-01-01"), date("2025-12-31")))
        );
        let back = Period::Custom(date("2025-01-01"), date("2025-12-31"))
            .range(today)
            .unwrap();
        assert_eq!(back.step(true, today), Some(Period::Year));
        let quarter = Period::Quarter.range(today).unwrap();
        assert_eq!(
            quarter.step(false, today),
            Some(Period::Custom(date("2026-07-01"), date("2026-09-30")))
        );
        let days = Period::custom("2026-12-10", "2026-12-16")
            .unwrap()
            .range(today)
            .unwrap();
        assert_eq!(
            days.step(false, today),
            Some(Period::Custom(date("2026-12-03"), date("2026-12-09")))
        );
        assert_eq!(
            days.step(true, today),
            Some(Period::Custom(date("2026-12-17"), date("2026-12-23")))
        );
        let near = Period::custom("2026-12-20", "2026-12-23")
            .unwrap()
            .range(today)
            .unwrap();
        assert_eq!(
            near.step(true, today),
            Some(Period::Custom(date("2026-12-24"), date("2026-12-24")))
        );
    }

    #[test]
    fn preserves_month_ends_and_custom_day_counts() {
        let today = date("2024-02-29");
        let r = Period::Month.range(today).unwrap();
        assert_eq!(r.previous_end, date("2024-01-31"));
        let r = Period::custom("2024-02-29", "2024-03-02")
            .unwrap()
            .range(today)
            .unwrap();
        assert_eq!(r.previous_start, date("2024-02-26"));
        assert_eq!(r.previous_end, date("2024-02-28"));
        assert_eq!(r.months().len(), 12);
        assert!(Period::custom("2023-02-29", "2024-01-01").is_none());
        assert!(Period::custom("2024-03-01", "2024-02-29").is_none());
        let r = Period::custom("2023-12-01", "2024-02-29")
            .unwrap()
            .range(today)
            .unwrap();
        assert_eq!(r.previous_start, date("2023-09-01"));
        assert_eq!(r.previous_end, date("2023-11-30"));
    }
}
