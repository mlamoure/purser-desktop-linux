//! The register's rows, read a page at a time as they come into view (issue #7; the spike's
//! note on #7: "Fetch pages on demand as the person scrolls (keep the register's REST paging),
//! never the whole account up front").
//!
//! The list is as long as the read's `total` from the first page; a row whose page has not
//! arrived draws as a placeholder. [`Paged::wanted`] says which pages to read for the rows in
//! view (nearest first, with one page ahead), never more than [`IN_FLIGHT`] at once, so a
//! fast scroll through 50,000 rows reads only the pages it stops near. At most [`KEEP_PAGES`]
//! pages are held; the least recently shown go first. New filters start a new generation and
//! answers for an older one are dropped; another order ([`Paged::reorder`]) does too and keeps
//! the length. A page whose answer changes the total, or which rows are on it, means the
//! offsets moved (a row was added, removed or moved): the other held pages are dropped and read
//! again as they come into view.
//!
//! A register's first read is [`HEAD`] rows (issue #33: a fifth of a page answers in about half
//! the time), and the rest of the first page is the next read. A window can be [`Paged::kept`]
//! when its page closes: its first pages, so the account shows its rows at once when it opens
//! again.

use super::wire::{Tx, TxPage};
use std::collections::{HashMap, HashSet, VecDeque};
use std::ops::Range;

/// Rows per read (the server's largest `limit`).
pub const PAGE: usize = 200;
/// Pages held at most (8,000 rows).
pub const KEEP_PAGES: usize = 40;
/// Reads in flight at most.
pub const IN_FLIGHT: usize = 2;
/// Rows in a register's first read (issue #33).
pub const HEAD: usize = 50;
/// Pages a kept window holds: the first page and the one read ahead of it, what an account
/// opened again shows and would read first.
pub const KEPT_PAGES: usize = 2;

#[derive(Clone, Debug, PartialEq)]
enum Slot {
    Loading(u64),
    Loaded(Vec<Tx>),
    Failed(String),
}

/// What an answer changed in a page that was already shown (for the glow).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Change {
    pub added: Vec<String>,
    /// (before, after) of rows whose values changed.
    pub changed: Vec<(Tx, Tx)>,
    pub removed: Vec<String>,
    /// Of `removed`, the rows that left the list: the total fell and no held page has them (a
    /// row pushed to the next page is only `removed`).
    pub left: Vec<String>,
    /// Rows moved between pages, so the other pages were dropped.
    pub shifted: bool,
}

impl Change {
    pub fn is_noop(&self) -> bool {
        self.added.is_empty() && self.changed.is_empty() && self.removed.is_empty()
    }
}

#[derive(Debug, Default)]
pub struct Paged {
    generation: u64,
    total: Option<usize>,
    pages: HashMap<usize, Slot>,
    used: VecDeque<usize>,
    /// The search's "Did you mean …?" (on an empty first page).
    pub did_you_mean: Option<String>,
    /// The first page holds only its head ([`HEAD`] rows) and the read of the whole page is
    /// on its way (the head stays shown meanwhile).
    filling: bool,
    /// A page arrived since the last [`Paged::reset`] or [`Paged::reorder`].
    answered: bool,
    /// The server can sort the list (its last answer said so).
    sorts: bool,
    /// The selected rows as they were read, kept through another order: their pages may not be
    /// read again.
    aside: Vec<Tx>,
}

impl Paged {
    /// New filters: forget every row, and answers still on their way.
    pub fn reset(&mut self) -> u64 {
        self.generation += 1;
        self.total = None;
        self.pages.clear();
        self.used.clear();
        self.did_you_mean = None;
        self.filling = false;
        self.answered = false;
        self.aside.clear();
        self.generation
    }

    /// The same rows in another order: forget where they were, and answers still on their way.
    /// How many there are does not change, so the list keeps its length and draws placeholders
    /// until its first page arrives. The rows `selected` stay readable ([`Paged::row`]).
    pub fn reorder<'a>(&mut self, selected: impl IntoIterator<Item = &'a str>) -> u64 {
        let total = self.total;
        let aside = selected
            .into_iter()
            .filter_map(|id| self.row(id).cloned())
            .collect();
        self.reset();
        self.total = total;
        self.aside = aside;
        self.generation
    }

    /// Nothing has arrived yet for these filters and this order.
    pub fn is_waiting(&self) -> bool {
        !self.answered
    }

    /// The server can sort this list.
    pub fn sorts(&self) -> bool {
        self.sorts
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// A window of one row (a hosted account page acting on a row another list shows).
    pub fn hold(tx: Tx) -> Paged {
        Paged {
            total: Some(1),
            answered: true,
            pages: HashMap::from([(0, Slot::Loaded(vec![tx]))]),
            used: VecDeque::from([0]),
            ..Paged::default()
        }
    }

    /// The read's total, once the first answer came.
    pub fn total(&self) -> Option<usize> {
        self.total
    }

    /// The list's length.
    pub fn len(&self) -> usize {
        self.total.unwrap_or(0)
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn page_of(ix: usize) -> usize {
        ix / PAGE
    }

    pub fn get(&self, ix: usize) -> Option<&Tx> {
        match self.pages.get(&Self::page_of(ix))? {
            Slot::Loaded(rows) => rows.get(ix % PAGE),
            _ => None,
        }
    }

    /// The first failure among the held pages, to say.
    pub fn failure(&self) -> Option<&str> {
        self.pages.values().find_map(|s| match s {
            Slot::Failed(e) => Some(e.as_str()),
            _ => None,
        })
    }

    /// The page is held whole (not only its head).
    pub fn is_loaded(&self, page: usize) -> bool {
        matches!(self.pages.get(&page), Some(Slot::Loaded(_))) && !self.short(page)
    }

    /// The page holds fewer rows than the total says it has: the first read's head.
    fn short(&self, page: usize) -> bool {
        let Some(total) = self.total else {
            return false;
        };
        let expected = total.saturating_sub(page * PAGE).min(PAGE);
        matches!(self.pages.get(&page), Some(Slot::Loaded(rows)) if rows.len() < expected)
    }

    /// The `limit` to read `page` with: [`HEAD`] for the register's first read, else [`PAGE`].
    pub fn limit(&self, page: usize) -> usize {
        if page == 0 && self.is_waiting() {
            HEAD
        } else {
            PAGE
        }
    }

    pub fn in_flight(&self) -> usize {
        self.pages
            .values()
            .filter(|s| matches!(s, Slot::Loading(g) if *g == self.generation))
            .count()
            + usize::from(self.filling)
    }

    /// The pages to read now for the rows in `visible`: the pages it touches, then the next and
    /// the one before, nearest first, that are not held or on their way (the first page while
    /// it holds only its head counts as not held); none past the end, and only as many as
    /// leave [`IN_FLIGHT`] reads running. Before the first answer, page 0 (its head).
    pub fn wanted(&self, visible: Range<usize>) -> Vec<usize> {
        let free = IN_FLIGHT.saturating_sub(self.in_flight());
        if free == 0 {
            return Vec::new();
        }
        let Some(total) = self.total else {
            return if self.pages.contains_key(&0) {
                Vec::new()
            } else {
                vec![0]
            };
        };
        let last_page = total.saturating_sub(1) / PAGE;
        let first = Self::page_of(visible.start.min(total.saturating_sub(1)));
        let last = Self::page_of(visible.end.saturating_sub(1).max(visible.start))
            .min(last_page)
            .max(first);
        let mut order: Vec<usize> = (first..=last).collect();
        order.push(last + 1);
        if first > 0 {
            order.push(first - 1);
        }
        order
            .into_iter()
            .filter(|p| {
                total > 0
                    && *p <= last_page
                    && (!self.pages.contains_key(p) || (self.short(*p) && !self.filling))
            })
            .take(free)
            .collect()
    }

    /// A read of `page` was sent. A page that holds its head keeps showing it meanwhile.
    pub fn start(&mut self, page: usize) {
        if self.short(page) {
            self.filling = true;
        } else {
            self.pages.insert(page, Slot::Loading(self.generation));
        }
    }

    /// The rows in `visible` were shown: their pages are the most recently used.
    pub fn touch(&mut self, visible: Range<usize>) {
        if visible.is_empty() {
            return;
        }
        let first = Self::page_of(visible.start);
        let last = Self::page_of(visible.end - 1);
        for p in first..=last {
            self.used.retain(|&u| u != p);
            self.used.push_back(p);
        }
    }

    /// A page's answer (or failure) for `generation`. Answers for an older generation are
    /// dropped (None). `keep` are the pages that must stay (the ones in view). Returns what
    /// changed in a page that was shown before.
    pub fn answer(
        &mut self,
        generation: u64,
        page: usize,
        result: Result<TxPage, String>,
        keep: &HashSet<usize>,
    ) -> Option<Change> {
        if generation != self.generation {
            return None;
        }
        if page == 0 {
            self.filling = false;
        }
        let answer = match result {
            Ok(a) => a,
            Err(e) => {
                self.pages.insert(page, Slot::Failed(e));
                return Some(Change::default());
            }
        };
        // The head filling up to its page brings rows nobody moved.
        let whole = self.is_loaded(page);
        self.answered = true;
        self.sorts = answer.sorts;
        let mut change = Change::default();
        let fell = self.total.is_some_and(|t| answer.total < t);
        change.shifted = self.total.is_some_and(|t| t != answer.total);
        self.total = Some(answer.total);
        if page == 0 {
            self.did_you_mean = answer.did_you_mean.clone();
        }
        if let Some(Slot::Loaded(old)) = self.pages.get(&page) {
            let before: HashMap<&str, &Tx> = old.iter().map(|t| (t.id.as_str(), t)).collect();
            let now: HashSet<&str> = answer.items.iter().map(|t| t.id.as_str()).collect();
            for t in &answer.items {
                match before.get(t.id.as_str()) {
                    None => change.added.push(t.id.clone()),
                    Some(o) if *o != t => change.changed.push(((*o).clone(), t.clone())),
                    Some(_) => {}
                }
            }
            change.removed = old
                .iter()
                .filter(|o| !now.contains(o.id.as_str()))
                .map(|o| o.id.clone())
                .collect();
            // A row that came or went with the total as it was moved to or from another page
            // (its date, or what the list is sorted by, changed): the rows between moved too.
            change.shifted |= whole && !(change.added.is_empty() && change.removed.is_empty());
        }
        if change.shifted {
            self.pages
                .retain(|p, s| *p == page || keep.contains(p) || matches!(s, Slot::Loading(_)));
        }
        self.pages.insert(page, Slot::Loaded(answer.items));
        self.used.retain(|&u| u != page);
        self.used.push_back(page);
        if fell {
            change.left = change
                .removed
                .iter()
                .filter(|id| self.position(id).is_none())
                .cloned()
                .collect();
        }
        self.evict(keep);
        Some(change)
    }

    /// Hold at most [`KEEP_PAGES`]: drop the least recently used, never one in `keep`.
    fn evict(&mut self, keep: &HashSet<usize>) {
        while self
            .pages
            .values()
            .filter(|s| matches!(s, Slot::Loaded(_)))
            .count()
            > KEEP_PAGES
        {
            let Some(pos) = self.used.iter().position(|p| !keep.contains(p)) else {
                break;
            };
            let p = self.used.remove(pos).expect("position is in range");
            self.pages.remove(&p);
        }
    }

    /// A row read again (an agent's change, the person's own write): replace it where held.
    pub fn replace(&mut self, tx: Tx) -> Option<Tx> {
        for slot in self.pages.values_mut() {
            if let Slot::Loaded(rows) = slot
                && let Some(r) = rows.iter_mut().find(|r| r.id == tx.id)
            {
                return Some(std::mem::replace(r, tx));
            }
        }
        None
    }

    /// Where a held row is in the list.
    pub fn position(&self, id: &str) -> Option<usize> {
        self.pages.iter().find_map(|(p, s)| match s {
            Slot::Loaded(rows) => rows.iter().position(|r| r.id == id).map(|i| p * PAGE + i),
            _ => None,
        })
    }

    /// A row by id: held, or selected before the list took another order.
    pub fn row(&self, id: &str) -> Option<&Tx> {
        self.held()
            .find(|t| t.id == id)
            .or_else(|| self.aside.iter().find(|t| t.id == id))
    }

    /// The rows `ids` ([`Paged::row`]) as the list has them, then those it has not read again.
    pub fn rows_in_order<'a>(&self, ids: impl IntoIterator<Item = &'a str>) -> Vec<&Tx> {
        let mut rows: Vec<&Tx> = ids.into_iter().filter_map(|id| self.row(id)).collect();
        rows.sort_by_key(|t| self.position(&t.id).unwrap_or(usize::MAX));
        rows
    }

    /// Every held row.
    pub fn held(&self) -> impl Iterator<Item = &Tx> {
        self.pages.values().flat_map(|s| match s {
            Slot::Loaded(rows) => rows.as_slice(),
            _ => &[],
        })
    }

    /// Forget a page (it will be read again when it comes into view).
    pub fn forget(&mut self, page: usize) {
        self.pages.remove(&page);
        if page == 0 {
            self.filling = false;
        }
    }

    /// What to keep of this window when its page closes (issue #33): its first [`KEPT_PAGES`]
    /// pages as they were last read, for the next visit to show at once while it reads the
    /// first page again. None before the first answer or when the first page is not held.
    pub fn kept(&self) -> Option<Paged> {
        let total = self.total?;
        let pages: HashMap<usize, Slot> = (0..KEPT_PAGES)
            .filter_map(|p| match self.pages.get(&p) {
                Some(Slot::Loaded(rows)) => Some((p, Slot::Loaded(rows.clone()))),
                _ => None,
            })
            .collect();
        if !pages.contains_key(&0) {
            return None;
        }
        Some(Paged {
            generation: self.generation + 1,
            total: Some(total),
            used: (0..KEPT_PAGES).filter(|p| pages.contains_key(p)).collect(),
            pages,
            did_you_mean: self.did_you_mean.clone(),
            filling: false,
            answered: true,
            sorts: self.sorts,
            aside: Vec::new(),
        })
    }
}

/// The footer's words, per page as the web says them: "Showing 201–400 of 50,000
/// transactions"; "0 transactions" when there are none.
pub fn showing(first: usize, last: usize, total: usize) -> String {
    if total == 0 {
        return "0 transactions".into();
    }
    let noun = if total == 1 {
        "transaction"
    } else {
        "transactions"
    };
    format!(
        "Showing {}–{} of {} {noun}",
        thousands(first + 1),
        thousands(last.min(total)),
        thousands(total)
    )
}

/// The rows of the page the focused row is on, as `(first index, one past the last)`.
pub fn page_bounds(focused: usize, total: usize) -> (usize, usize) {
    let start = Paged::page_of(focused) * PAGE;
    (start, (start + PAGE).min(total))
}

pub fn thousands(n: usize) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(offset: usize, n: usize, total: usize) -> TxPage {
        TxPage {
            items: (offset..offset + n)
                .map(|i| Tx {
                    id: format!("t{i}"),
                    date: "2026-12-13".into(),
                    status: "posted".into(),
                    ..Tx::default()
                })
                .collect(),
            total,
            limit: PAGE,
            offset,
            did_you_mean: None,
            sorts: false,
        }
    }

    #[test]
    fn another_order_keeps_the_length_and_reads_again_from_the_head() {
        let mut p = Paged::default();
        assert!(p.is_waiting() && !p.sorts());
        let g = p.generation();
        p.start(0);
        let mut first = page(0, 200, 900);
        first.sorts = true;
        p.answer(g, 0, Ok(first), &HashSet::new());
        assert!(!p.is_waiting() && p.sorts());
        p.start(1);
        let new = p.reorder(["t199", "t600"]);
        assert_eq!(p.total(), Some(900), "the same rows");
        assert!(p.is_waiting() && p.sorts());
        assert!(p.get(0).is_none(), "where they were is forgotten");
        assert_eq!(p.row("t199").unwrap().id, "t199", "a selected row stays");
        assert!(p.position("t199").is_none() && p.row("t1").is_none());
        assert_eq!(p.wanted(0..20), [0, 1]);
        assert_eq!(p.limit(0), HEAD);
        p.start(0);
        assert!(
            p.answer(g, 1, Ok(page(200, 200, 900)), &HashSet::new())
                .is_none(),
            "an answer in the order before"
        );
        let change = p
            .answer(new, 0, Ok(page(400, HEAD, 900)), &HashSet::new())
            .unwrap();
        assert!(change.is_noop() && !change.shifted);
        assert_eq!(p.get(0).unwrap().id, "t400");
        assert_eq!(p.wanted(0..20), [0, 1], "then the rest of the page");
    }

    #[test]
    fn a_row_that_moves_to_another_page_drops_the_pages_out_of_view() {
        let mut p = Paged::default();
        let g = p.generation();
        for n in 0..3 {
            p.start(n);
            p.answer(
                g,
                n,
                Ok(page(n * PAGE, PAGE, 900)),
                &HashSet::from([0, 1, 2]),
            );
        }
        // The first row now sorts last: the total is the same and every offset moved by one.
        let change = p
            .answer(g, 0, Ok(page(1, PAGE, 900)), &HashSet::from([0, 1]))
            .unwrap();
        assert!(change.shifted);
        assert_eq!(change.removed, ["t0"]);
        assert!(change.left.is_empty(), "it is still in the list");
        assert!(p.is_loaded(1), "in view: its own answer follows");
        assert!(!p.is_loaded(2), "read again when it comes into view");
        // A row that only changed moves nothing.
        let mut same = page(1, PAGE, 900);
        same.items[3].payee = Some("Contoso Coffee".into());
        let change = p.answer(g, 0, Ok(same), &HashSet::from([0])).unwrap();
        assert!(!change.shifted && change.changed.len() == 1);
        assert!(p.is_loaded(1));
    }

    #[test]
    fn reads_only_the_pages_in_view() {
        let mut p = Paged::default();
        assert_eq!(p.wanted(0..20), [0]);
        p.start(0);
        assert!(p.wanted(0..20).is_empty(), "page 0 is on its way");
        let g = p.generation();
        p.answer(g, 0, Ok(page(0, PAGE, 50_000)), &HashSet::new());
        assert_eq!(p.len(), 50_000);
        assert!(p.get(5).is_some());
        assert!(p.get(250).is_none());
        // The next page ahead of the rows in view.
        assert_eq!(p.wanted(0..20), [1]);
        // A jump far down reads where it landed (and the page after), not what lies between.
        assert_eq!(p.wanted(40_010..40_030), [200, 201]);
        p.start(200);
        p.start(201);
        assert!(p.wanted(40_010..40_030).is_empty(), "two reads at most");
    }

    #[test]
    fn the_first_read_is_a_head_and_the_rest_of_its_page_follows() {
        let mut p = Paged::default();
        let none = HashSet::new();
        assert_eq!(p.wanted(0..20), [0]);
        assert_eq!(p.limit(0), HEAD, "the first read is the head");
        p.start(0);
        let g = p.generation();
        p.answer(g, 0, Ok(page(0, HEAD, 50_000)), &none);
        assert_eq!(p.len(), 50_000);
        assert!(p.get(HEAD - 1).is_some());
        assert!(
            p.get(HEAD).is_none(),
            "the rest of the first page is not read yet"
        );
        assert!(!p.is_loaded(0), "a head is not the whole page");
        assert_eq!(p.limit(0), PAGE);
        assert_eq!(
            p.wanted(0..20),
            [0, 1],
            "the whole first page, then the next"
        );
        p.start(0);
        assert!(
            p.get(0).is_some(),
            "the head stays shown while its page is read"
        );
        assert_eq!(p.in_flight(), 1);
        assert_eq!(p.wanted(0..20), [1], "the first page is on its way");
        p.answer(g, 0, Ok(page(0, PAGE, 50_000)), &none);
        assert!(p.is_loaded(0));
        assert!(p.get(PAGE - 1).is_some());
        assert_eq!(p.in_flight(), 0);
    }

    #[test]
    fn a_register_shorter_than_its_head_is_whole_after_one_read() {
        let mut p = Paged::default();
        p.start(0);
        let g = p.generation();
        p.answer(g, 0, Ok(page(0, 30, 30)), &HashSet::new());
        assert!(p.is_loaded(0));
        assert!(p.wanted(0..30).is_empty());
    }

    #[test]
    fn a_kept_window_holds_its_first_pages() {
        assert!(
            Paged::default().kept().is_none(),
            "nothing read, nothing kept"
        );
        let mut p = Paged::default();
        let g = p.generation();
        let none = HashSet::new();
        for i in [0, 1, 5] {
            p.answer(g, i, Ok(page(i * PAGE, PAGE, 50_000)), &none);
        }
        p.start(7);
        let k = p.kept().unwrap();
        assert_eq!(k.total(), Some(50_000));
        assert!(k.is_loaded(0) && k.is_loaded(1));
        assert!(k.get(5 * PAGE).is_none(), "only the first pages are kept");
        assert_eq!(k.in_flight(), 0, "no read of the closed page is waited for");
        assert_ne!(
            k.generation(),
            g,
            "answers for the closed page are not taken"
        );
        assert!(k.wanted(0..20).is_empty(), "the rows in view are held");
    }

    #[test]
    fn answers_for_old_filters_are_dropped() {
        let mut p = Paged::default();
        let g = p.generation();
        p.start(0);
        let g2 = p.reset();
        assert_ne!(g, g2);
        assert!(
            p.answer(g, 0, Ok(page(0, 10, 10)), &HashSet::new())
                .is_none()
        );
        assert_eq!(p.total(), None);
    }

    #[test]
    fn a_changed_page_says_what_changed_and_a_moved_total_drops_the_rest() {
        let mut p = Paged::default();
        let g = p.generation();
        let none = HashSet::new();
        p.answer(g, 0, Ok(page(0, PAGE, 1000)), &none);
        p.answer(g, 1, Ok(page(PAGE, PAGE, 1000)), &none);
        p.answer(g, 3, Ok(page(3 * PAGE, PAGE, 1000)), &none);
        let mut fresh = page(0, PAGE, 1001);
        fresh.items.insert(
            0,
            Tx {
                id: "new".into(),
                ..Tx::default()
            },
        );
        fresh.items[1].payee = Some("Contoso Coffee".into());
        let gone = fresh.items.pop().unwrap().id;
        let keep: HashSet<usize> = [0, 1].into();
        let c = p.answer(g, 0, Ok(fresh), &keep).unwrap();
        assert_eq!(c.added, ["new"]);
        assert_eq!(c.changed.len(), 1);
        assert_eq!(c.removed, [gone]);
        assert!(c.shifted);
        assert!(p.is_loaded(1), "a page in view stays");
        assert!(!p.is_loaded(3), "a page out of view is read again");
        assert_eq!(p.position("new"), Some(0));
    }

    #[test]
    fn holds_a_bounded_number_of_pages() {
        let mut p = Paged::default();
        let g = p.generation();
        for i in 0..(KEEP_PAGES + 5) {
            p.touch(i * PAGE..i * PAGE + 1);
            p.answer(g, i, Ok(page(i * PAGE, PAGE, 100_000)), &HashSet::from([i]));
        }
        assert!(!p.is_loaded(0), "the least recently shown page went");
        assert!(p.is_loaded(KEEP_PAGES + 4));
        assert_eq!(p.held().count(), KEEP_PAGES * PAGE);
    }

    #[test]
    fn the_footer_counts_per_page() {
        assert_eq!(
            showing(0, 200, 50_000),
            "Showing 1–200 of 50,000 transactions"
        );
        assert_eq!(page_bounds(250, 50_000), (200, 400));
        assert_eq!(page_bounds(49_999, 50_000), (49_800, 50_000));
        assert_eq!(showing(0, 1, 1), "Showing 1–1 of 1 transaction");
        assert_eq!(showing(0, 0, 0), "0 transactions");
    }
}
