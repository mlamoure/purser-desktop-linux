//! Finding one transaction in a register that holds only the pages in view (L46): a search
//! result or an answer's reference names a row that may be thousands of rows down.
//!
//! The server lists a register newest first (date, then creation, then id, all descending), so
//! the rows dated after the transaction's day come before it: their count (one read with
//! `start` set to the next day and `limit=1`, its `total`) is the offset of that day's first
//! row. The page holding that offset is read and searched; a day whose rows run past the page
//! goes on to the next pages. Only if that fails (the register's filters leave the row out of
//! that position, or a day holds more rows than [`MAX_PAGES`] pages) does the page fall back to
//! the register filtered to the row's day, as a chart day opens it.

use super::views::Filters;
use super::window::{PAGE, Paged};
use super::wire::Tx;
use crate::bills::dates;

/// Pages searched forward from the day's first row before falling back to the day filter.
pub const MAX_PAGES: usize = 3;

/// The day after `day` (`YYYY-MM-DD`), or `None` when `day` is not one.
pub fn next_day(day: &str) -> Option<String> {
    dates::parse(day.get(..10)?).map(|d| dates::iso(d + 1))
}

/// The read whose `total` is the number of rows the register lists before `day`'s first row.
pub fn newer_rows_path(
    filters: &Filters,
    account_id: &str,
    today: &str,
    day: &str,
) -> Option<String> {
    let mut f = filters.clone();
    let next = next_day(day)?;
    // A typed start later than the row's day would leave the row out anyway.
    if f.start.is_empty() || f.start < next {
        f.start = next;
    }
    Some(f.path(account_id, today, 0, 1))
}

/// A search for one row, under way.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Seek {
    pub id: String,
    /// The row's day (`YYYY-MM-DD`).
    pub day: String,
    /// The offset of the day's first row: where the list scrolls to.
    pub offset: usize,
    /// The page being searched.
    pub page: usize,
    /// Pages searched so far.
    pub tried: usize,
}

/// What a seek does once its page is held.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    /// The row is at this index: select it.
    Found(usize),
    /// Read and search the next page (scroll to its first row).
    Next(usize),
    /// Filter the register to the row's day instead.
    Fallback,
    /// The page is not held yet.
    Wait,
}

impl Seek {
    pub fn new(id: String, day: String, offset: usize) -> Self {
        Seek {
            id,
            day,
            offset,
            page: Paged::page_of(offset),
            tried: 1,
        }
    }

    /// Search the held page.
    pub fn step(&mut self, paged: &Paged) -> Step {
        if let Some(ix) = paged.position(&self.id) {
            return Step::Found(ix);
        }
        if !paged.is_loaded(self.page) {
            return Step::Wait;
        }
        let total = paged.len();
        let last = ((self.page + 1) * PAGE).min(total).saturating_sub(1);
        // The day goes on past this page: its row may be on the next one.
        let day_continues = paged.get(last).is_some_and(|t: &Tx| t.date >= self.day);
        let next = self.page + 1;
        if day_continues && next * PAGE < total && self.tried < MAX_PAGES {
            self.page = next;
            self.tried += 1;
            return Step::Next(next * PAGE);
        }
        Step::Fallback
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_next_day_crosses_months_and_years() {
        assert_eq!(next_day("2026-12-31").as_deref(), Some("2027-01-01"));
        assert_eq!(next_day("2024-02-28").as_deref(), Some("2024-02-29"));
        assert_eq!(next_day("not a day"), None);
    }

    #[test]
    fn the_newer_rows_read_counts_from_the_next_day() {
        let path =
            newer_rows_path(&Filters::default(), "acct", "2026-12-13", "2026-10-11").unwrap();
        assert!(path.contains("start=2026-10-12"), "{path}");
        assert!(path.contains("limit=1"), "{path}");
        assert!(path.contains("account=acct"), "{path}");
    }

    fn rows(range: std::ops::Range<usize>, day_of: impl Fn(usize) -> String) -> Vec<Tx> {
        range
            .map(|i| Tx {
                id: format!("t{i}"),
                date: day_of(i),
                ..Tx::default()
            })
            .collect()
    }

    fn load(paged: &mut Paged, page: usize, total: usize, day_of: &dyn Fn(usize) -> String) {
        let start = page * PAGE;
        let answer = super::super::wire::TxPage {
            items: rows(start..((page + 1) * PAGE).min(total), day_of),
            total,
            limit: PAGE,
            offset: start,
            did_you_mean: None,
            sorts: false,
        };
        let g = paged.generation();
        paged.start(page);
        paged.answer(g, page, Ok(answer), &Default::default());
    }

    #[test]
    fn a_day_running_past_its_page_is_found_on_the_next() {
        // Rows 180..260 are one day; the row looked for is 230.
        let day_of = |i: usize| {
            if i < 180 {
                "2026-12-10".to_string()
            } else if i < 260 {
                "2026-12-01".to_string()
            } else {
                "2026-11-01".to_string()
            }
        };
        let mut paged = Paged::default();
        load(&mut paged, 0, 450, &day_of);
        let mut seek = Seek::new("t230".into(), "2026-12-01".into(), 180);
        assert_eq!(seek.page, 0);
        assert_eq!(seek.step(&paged), Step::Next(200));
        assert_eq!(seek.step(&paged), Step::Wait, "page 1 is not held yet");
        load(&mut paged, 1, 450, &day_of);
        assert_eq!(seek.step(&paged), Step::Found(230));
    }

    #[test]
    fn a_row_not_where_its_day_says_falls_back_to_the_day() {
        let day_of = |i: usize| format!("2026-{:02}-01", 12 - (i / 100).min(11));
        let mut paged = Paged::default();
        load(&mut paged, 0, 450, &day_of);
        // Its day ends on this page, and the row is not on it.
        let mut seek = Seek::new("elsewhere".into(), "2026-12-01".into(), 0);
        assert_eq!(seek.step(&paged), Step::Fallback);
    }
}
