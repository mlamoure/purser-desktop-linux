//! The register's views and filters (the web's `registerViews.ts` and the account page's
//! filter row): All activity (narrowed to Pending or Posted), Not cleared, Upcoming; search;
//! dates; Needs review; Show voided. They become `GET /transactions`'s query, and the agent's
//! view filters (what the person is looking at travels with a question).

use super::order::Order;
use serde_json::{Map, Value, json};

/// The register's three views (server #1186, decision 229), as tabs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum View {
    #[default]
    All,
    NotCleared,
    Upcoming,
}

impl View {
    pub const ALL: [View; 3] = [View::All, View::NotCleared, View::Upcoming];

    pub fn label(self) -> &'static str {
        match self {
            View::All => "All activity",
            View::NotCleared => "Not cleared",
            View::Upcoming => "Upcoming",
        }
    }

    /// The tab's tooltip, by whether the account has a bank feed.
    pub fn hint(self, has_feed: bool) -> &'static str {
        match self {
            View::All if !has_feed => "Pending and posted transactions",
            View::All => {
                "Pending and posted transactions, with the entries still waiting for the bank's transaction"
            }
            View::NotCleared => "Transactions still to clear on this account",
            View::Upcoming => {
                "Plans: scheduled transactions and entries dated ahead. Not in the balance yet"
            }
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            View::All => "all",
            View::NotCleared => "unmatched",
            View::Upcoming => "upcoming",
        }
    }
}

/// All activity's secondary filter.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Shown {
    #[default]
    All,
    Pending,
    Posted,
}

impl Shown {
    pub const ALL: [Shown; 3] = [Shown::All, Shown::Pending, Shown::Posted];

    pub fn label(self) -> &'static str {
        match self {
            Shown::All => "All",
            Shown::Pending => "Pending",
            Shown::Posted => "Posted",
        }
    }
}

/// Everything that decides which rows the register lists.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Filters {
    pub view: View,
    pub shown: Shown,
    /// The search, as typed (sent once typing pauses).
    pub q: String,
    /// `YYYY-MM-DD`, or empty.
    pub start: String,
    pub end: String,
    pub review_only: bool,
    pub show_voided: bool,
    /// The column it is sorted by: not a filter, but kept and read with them.
    pub order: Order,
}

impl Filters {
    /// The `status` the web sends (`STATUS_QUERY`), with All activity's narrowing.
    pub fn statuses(&self) -> &'static [&'static str] {
        match (self.view, self.shown) {
            (View::All, Shown::All) => &["pending", "posted", "unmatched"],
            (View::All, Shown::Pending) => &["pending"],
            (View::All, Shown::Posted) => &["posted"],
            (View::NotCleared, _) => &["unmatched"],
            (View::Upcoming, _) => &["upcoming"],
        }
    }

    /// The register's `status` value as the agent hears it (`RegisterStatus`).
    pub fn status_key(&self) -> &'static str {
        match (self.view, self.shown) {
            (View::All, Shown::All) => "all",
            (View::All, Shown::Pending) => "pending",
            (View::All, Shown::Posted) => "posted",
            (v, _) => v.key(),
        }
    }

    /// The end the read uses: Pending or Posted never reach past today (the web's
    /// `registerEnd`).
    pub fn end_for(&self, today: &str) -> String {
        let narrowed = self.view == View::All && self.shown != Shown::All;
        if narrowed && (self.end.is_empty() || self.end.as_str() > today) && !today.is_empty() {
            today.to_string()
        } else {
            self.end.clone()
        }
    }

    /// A search, a date, Needs review or Show voided narrows the list.
    pub fn filtered(&self) -> bool {
        !self.q.trim().is_empty()
            || !self.start.is_empty()
            || !self.end.is_empty()
            || self.review_only
            || self.show_voided
    }

    /// `GET /transactions`'s query for one page of the register.
    pub fn query(
        &self,
        account_id: &str,
        today: &str,
        offset: usize,
        limit: usize,
    ) -> Vec<(String, String)> {
        let mut q: Vec<(String, String)> = vec![("account".into(), account_id.into())];
        for s in self.statuses() {
            q.push(("status".into(), (*s).into()));
        }
        q.push(("limit".into(), limit.to_string()));
        q.push(("offset".into(), offset.to_string()));
        if self.review_only {
            q.push(("needs_review".into(), "true".into()));
        }
        if self.show_voided {
            q.push(("include_voided".into(), "true".into()));
        }
        let search = self.q.trim();
        if !search.is_empty() {
            q.push(("q".into(), search.into()));
        }
        if !self.start.is_empty() {
            q.push(("start".into(), self.start.clone()));
        }
        let end = self.end_for(today);
        if !end.is_empty() {
            q.push(("end".into(), end));
        }
        q.extend(self.order.pairs());
        q
    }

    /// The path and query for one page.
    pub fn path(&self, account_id: &str, today: &str, offset: usize, limit: usize) -> String {
        let q = self.query(account_id, today, offset, limit);
        let pairs: Vec<(&str, &str)> = q.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        crate::bills::with_query("/transactions", &pairs)
    }

    /// The agent's view filters (the web's `agentFilters`), with the order the rows are in and
    /// the page's offset in it.
    pub fn agent_filters(&self, today: &str, offset: usize) -> Map<String, Value> {
        let mut m = Map::new();
        m.insert("status".into(), json!(self.status_key()));
        if self.review_only {
            m.insert("needs_review".into(), json!(true));
        }
        if self.show_voided {
            m.insert("include_voided".into(), json!(true));
        }
        if !self.q.trim().is_empty() {
            m.insert("q".into(), json!(self.q.trim()));
        }
        if !self.start.is_empty() {
            m.insert("start".into(), json!(self.start));
        }
        let end = self.end_for(today);
        if !end.is_empty() {
            m.insert("end".into(), json!(end));
        }
        self.order.describe(&mut m);
        if offset > 0 {
            m.insert("offset".into(), json!(offset));
        }
        m
    }
}

/// The "Needs review" count's read: this account's rows that need review (one row asked for,
/// the total read).
pub fn review_count_path(account_id: &str) -> String {
    crate::bills::with_query(
        "/transactions",
        &[
            ("account", account_id),
            ("status", "pending"),
            ("status", "posted"),
            ("needs_review", "true"),
            ("limit", "1"),
        ],
    )
}

/// A typed date is a whole `YYYY-MM-DD` day (or empty).
pub fn valid_day(s: &str) -> bool {
    let s = s.trim();
    s.is_empty() || crate::bills::dates::parse(s).is_some_and(|d| crate::bills::dates::iso(d) == s)
}

/// The search syntax, one key from the search box (the web's `SearchHelp`).
pub const SEARCH_HELP_LEAD: &str =
    "Every part must match. Case, accents and punctuation are ignored.";

pub const SEARCH_EXAMPLES: [(&str, &str); 13] = [
    ("coffee", "payee, bank text or memo contains it"),
    ("whole foods", "both words, anywhere"),
    ("\"whole foods\"", "the exact phrase"),
    ("-refund", "leave out rows that match"),
    (
        "payee:costco",
        "only the payee (also desc: for bank text, memo:)",
    ),
    ("account:checking", "account name or path"),
    ("category:dining", "category, with its subcategories"),
    ("amount:>100", "size of the amount (also 42.10, 10..20)"),
    ("is:debit", "money out (is:credit for money in)"),
    (
        "date:2026-10",
        "a year, month or day; also 2026-01..2026-03",
    ),
    ("status:pending", "pending, posted, expected or void"),
    (
        "is:needs-review",
        "needs review: no category, or a reconciliation adjustment",
    ),
    ("-is:needs-review", "every row that does not need review"),
];

/// The register's date presets (the "Any date" control, §17.3; the web has two date inputs and
/// no presets): This month, Last month, Last 30 days, This year, Last year, from `today`
/// (`YYYY-MM-DD`). Empty when today is not known yet.
pub fn date_presets(today: &str) -> Vec<(&'static str, String, String)> {
    use crate::kit::values::{days_in_month, ymd};
    let Some((y, m, _)) = ymd(today) else {
        return Vec::new();
    };
    let day = |y: i32, m: u32, d: u32| format!("{y:04}-{m:02}-{d:02}");
    let (ly, lm) = if m == 1 { (y - 1, 12) } else { (y, m - 1) };
    let thirty = crate::kit::date_field::step(today, -29).unwrap_or_else(|| today.to_string());
    vec![
        ("This month", day(y, m, 1), day(y, m, days_in_month(y, m))),
        (
            "Last month",
            day(ly, lm, 1),
            day(ly, lm, days_in_month(ly, lm)),
        ),
        ("Last 30 days", thirty, today.to_string()),
        ("This year", day(y, 1, 1), day(y, 12, 31)),
        ("Last year", day(y - 1, 1, 1), day(y - 1, 12, 31)),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn get<'a>(q: &'a [(String, String)], k: &str) -> Vec<&'a str> {
        q.iter()
            .filter(|(key, _)| key == k)
            .map(|(_, v)| v.as_str())
            .collect()
    }

    #[test]
    fn views_send_the_webs_statuses() {
        let mut f = Filters::default();
        let q = f.query("a1", "2026-12-13", 0, 200);
        assert_eq!(get(&q, "status"), ["pending", "posted", "unmatched"]);
        // How a row got its category is in its History (purser#1484): the read no longer asks.
        assert!(get(&q, "with_category_provenance").is_empty());
        f.view = View::NotCleared;
        assert_eq!(
            get(&f.query("a1", "2026-12-13", 0, 200), "status"),
            ["unmatched"]
        );
        f.view = View::Upcoming;
        assert_eq!(f.status_key(), "upcoming");
    }

    #[test]
    fn pending_and_posted_stop_at_today() {
        let f = Filters {
            shown: Shown::Posted,
            ..Filters::default()
        };
        assert_eq!(
            get(&f.query("a1", "2026-12-13", 200, 200), "end"),
            ["2026-12-13"]
        );
        assert_eq!(
            get(&f.query("a1", "2026-12-13", 200, 200), "offset"),
            ["200"]
        );
        let g = Filters {
            end: "2026-11-01".into(),
            shown: Shown::Pending,
            ..Filters::default()
        };
        assert_eq!(
            get(&g.query("a1", "2026-12-13", 0, 50), "end"),
            ["2026-11-01"]
        );
        // All activity keeps an end the person typed past today.
        let h = Filters {
            end: "2027-01-01".into(),
            ..Filters::default()
        };
        assert_eq!(h.end_for("2026-12-13"), "2027-01-01");
    }

    #[test]
    fn agent_filters_carry_what_is_shown() {
        let f = Filters {
            q: " coffee ".into(),
            review_only: true,
            start: "2026-12-01".into(),
            ..Filters::default()
        };
        let m = f.agent_filters("2026-12-13", 400);
        assert_eq!(m["status"], "all");
        assert_eq!(m["q"], "coffee");
        assert_eq!(m["needs_review"], true);
        assert_eq!(m["start"], "2026-12-01");
        assert_eq!(m["offset"], 400);
        assert!(f.filtered());
        assert!(!Filters::default().filtered());
    }

    #[test]
    fn the_order_travels_with_the_filters_and_is_not_one() {
        use crate::register::order::SortBy;
        let f = Filters {
            order: Order::default().pressed(SortBy::Payee),
            ..Filters::default()
        };
        let q = f.query("a1", "2026-12-13", 200, 200);
        assert_eq!(get(&q, "sort"), ["payee"]);
        assert_eq!(get(&q, "direction"), ["asc"]);
        assert_eq!(get(&q, "offset"), ["200"], "a sorted list pages by offset");
        assert!(!f.filtered());
        let m = f.agent_filters("2026-12-13", 400);
        assert_eq!(
            (&m["sort"], &m["direction"]),
            (&json!("payee"), &json!("asc"))
        );
        assert_eq!(m["offset"], 400);
        let usual = Filters::default().agent_filters("2026-12-13", 0);
        assert!(!usual.contains_key("sort"));
        assert!(get(&Filters::default().query("a1", "", 0, 50), "sort").is_empty());
    }

    #[test]
    fn typed_days_are_checked() {
        assert!(valid_day(""));
        assert!(valid_day("2026-12-13"));
        assert!(!valid_day("2026-13-01"));
        assert!(!valid_day("12/13/2026"));
    }

    #[test]
    fn the_date_presets_are_whole_months_and_years() {
        let p = date_presets("2026-03-14");
        assert_eq!(
            p[0],
            ("This month", "2026-03-01".into(), "2026-03-31".into())
        );
        assert_eq!(
            p[1],
            ("Last month", "2026-02-01".into(), "2026-02-28".into())
        );
        assert_eq!(
            p[2],
            ("Last 30 days", "2026-02-13".into(), "2026-03-14".into())
        );
        assert_eq!(
            p[4],
            ("Last year", "2025-01-01".into(), "2025-12-31".into())
        );
        assert_eq!(date_presets("2027-01-05")[1].1, "2026-12-01");
        assert!(date_presets("").is_empty());
    }
}
