//! Transactions' filters, one row above the list (finding T3, design P7): the Account choice,
//! the posting-account filter while one is applied (`kit::filters::AccountsFilter`, as the
//! web's "Account filters" popover, which shows only when a link set them), the Category and
//! Status choices, one "Any date" control with presets (`kit::filters::DateRange`), Needs
//! review as a toggle chip, the payee as a removable chip (the web's tag: there is no payee
//! control), and Clear filters while any is set. Nothing opens a page of its own; the list
//! stays in view.
use super::*;
use crate::bills::dates::{civil, days_from_civil, iso, parse, today};
use crate::kit::controls::{self, Kind};
use crate::kit::filters::{
    self as kit_filters, AccountFilter, AccountsFilter, AccountsFilterEvent, DateRange,
    DateRangeEvent, Preset,
};

fn ranges(day: i64) -> [(&'static str, String, String); 4] {
    let (year, month, _) = civil(day);
    let first = days_from_civil(year, month, 1);
    let (prev_year, prev_month, _) = civil(first - 1);
    [
        ("All dates", String::new(), String::new()),
        ("Month to date", iso(first), iso(day)),
        (
            "Last month",
            iso(days_from_civil(prev_year, prev_month, 1)),
            iso(first - 1),
        ),
        ("Last 30 days", iso(day - 29), iso(day)),
    ]
}

/// The date control's presets: the page's ranges, without "All dates" (Clear is that).
fn presets() -> Vec<Preset> {
    parse(&today())
        .map(|day| {
            ranges(day)
                .into_iter()
                .skip(1)
                .map(|(label, start, end)| Preset {
                    label: label.into(),
                    start: Some(start),
                    end: Some(end),
                })
                .collect()
        })
        .unwrap_or_default()
}

use crate::pages::bills::widgets::{Choice, Opt};
pub(super) struct Controls {
    pub filters: search::Filters,
    account: Choice,
    pub(super) review_count: Option<u64>,
    pub(super) review_sub: Option<live::Subscription>,
    review_scope: String,
    category: Choice,
    status: Choice,
    categories: Vec<Opt>,
    /// The posting-account filter (include and exclude accounts and types).
    posting: Entity<AccountsFilter>,
    dates: Entity<DateRange>,
}
impl Controls {
    pub(super) fn invalidate_review(&mut self) {
        self.review_scope.clear();
    }
    pub fn new(
        filters: search::Filters,
        window: &mut Window,
        cx: &mut Context<SearchPage>,
    ) -> Self {
        let mut choice = |key: &'static str, options: Vec<Opt>| {
            Choice::new(
                options,
                filters.get(key),
                true,
                window,
                cx,
                move |page: &mut SearchPage, value, _, cx| page.set_filter(key, &value, cx),
            )
        };
        let account = choice("account", vec![]);
        let category = choice("category", vec![]);
        let status = choice(
            "status",
            Opt::list(&[
                ("", "All activity"),
                ("pending", "Pending only"),
                ("posted", "Posted only"),
                ("unmatched", "Not cleared"),
                ("upcoming", "Upcoming"),
            ]),
        );
        let posting = cx.new(|cx| {
            let mut f = AccountsFilter::new("transactions-accounts", cx);
            f.set_filter(
                AccountFilter::from_pairs(filters.0.iter().map(|(k, v)| (k.as_str(), v.as_str()))),
                cx,
            );
            f
        });
        cx.subscribe(
            &posting,
            |page: &mut SearchPage, _, ev: &AccountsFilterEvent, cx| {
                let AccountsFilterEvent::Changed(f) = ev;
                if let Some(c) = page.controls.as_mut() {
                    c.filters
                        .0
                        .retain(|(k, _)| !kit_filters::KEYS.contains(&k.as_str()));
                    c.filters.0.extend(f.pairs());
                }
                page.run(page.query.clone(), cx);
            },
        )
        .detach();
        let (start, end) = (
            filters.get("start").to_string(),
            filters.get("end").to_string(),
        );
        let dates = cx.new(|cx| {
            let mut d = DateRange::new(
                "transactions-dates",
                "Any date",
                presets(),
                &today(),
                window,
                cx,
            );
            let day = |v: &str| (!v.is_empty()).then(|| v.to_string());
            if !start.is_empty() || !end.is_empty() {
                d.set_value(Some((day(&start), day(&end))), window, cx);
            }
            d
        });
        cx.subscribe(
            &dates,
            |page: &mut SearchPage, _, ev: &DateRangeEvent, cx| {
                let DateRangeEvent::Changed(range) = ev;
                let (a, b) = range.clone().unwrap_or_default();
                if let Some(c) = page.controls.as_mut() {
                    c.filters.set("start", a.as_deref().unwrap_or_default());
                    c.filters.set("end", b.as_deref().unwrap_or_default());
                }
                page.run(page.query.clone(), cx);
            },
        )
        .detach();
        Self {
            filters,
            account,
            review_count: None,
            review_sub: None,
            review_scope: String::new(),
            category,
            status,
            categories: Vec::new(),
            posting,
            dates,
        }
    }
    pub fn set_categories(&mut self, categories: &[Named]) {
        self.categories = vec![Opt::new("", "All categories")];
        let selected = self.filters.get("category");
        if !selected.is_empty() && !categories.iter().any(|c| c.path == selected) {
            self.categories
                .push(Opt::new(selected, selected.to_string()));
        }
        // The category's name with its parents where the name alone is unclear (§17.4).
        let names = crate::kit::values::Names::new(
            categories
                .iter()
                .map(|c| (c.path.as_str(), c.name.as_str())),
        );
        self.categories.extend(
            categories
                .iter()
                .map(|c| Opt::new(c.path.clone(), names.with_parents(&c.path))),
        );
    }

    /// The accounts the posting-account filter lists (an `/accounts` read).
    pub(super) fn set_accounts(&self, accounts: &[Named], cx: &mut App) {
        let list = accounts
            .iter()
            .filter(|a| !a.is_virtual)
            .map(|a| kit_filters::Account {
                id: a.id.clone(),
                name: a.name.clone(),
                account_type: a.account_type.clone(),
                closed: a.closed_at.is_some(),
            })
            .collect();
        self.posting.update(cx, |f, cx| f.set_accounts(list, cx));
    }
}
impl SearchPage {
    pub fn transactions(
        query: &str,
        state: Entity<AppState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let filters = search::Filters::parse(query);
        let mut page = Self::new(String::new(), state, window, cx);
        let q = filters.get("q").to_owned();
        page.controls = Some(Controls::new(filters, window, cx));
        page.order = Order::parse(query);
        page.input
            .update(cx, |s, cx| s.set_value(q.clone(), window, cx));
        page.run(q, cx);
        page.resume = url::form_urlencoded::parse(query.as_bytes())
            .find(|(k, _)| k == "offset")
            .and_then(|(_, v)| v.parse().ok());
        page
    }
    pub(super) fn set_filter(&mut self, key: &str, value: &str, cx: &mut Context<Self>) {
        if let Some(c) = self.controls.as_mut() {
            c.filters.set(key, value);
        }
        self.run(self.query.clone(), cx);
    }
    pub(super) fn params(&self, page: usize) -> Vec<(String, String)> {
        let mut pairs = match &self.controls {
            Some(c) => c.filters.pairs(page * PAGE, PAGE),
            None => search::query(&self.query, page * PAGE, PAGE),
        };
        pairs.extend(self.order.pairs());
        pairs
    }
    pub(super) fn request_path(&self, page: usize) -> String {
        let pairs = self.params(page);
        let refs: Vec<_> = pairs
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        crate::bills::with_query("/transactions", &refs)
    }

    /// Clear filters: every filter and the search.
    fn clear_filters(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.controls = Some(Controls::new(Default::default(), w, cx));
        self.read_names(cx);
        self.input.update(cx, |s, cx| s.set_value("", w, cx));
        self.timer = None;
        self.run(String::new(), cx);
    }

    /// The filter row under the search field.
    pub(super) fn controls_view(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let c = self.controls.as_mut()?;
        let mut accounts = vec![Opt::new("", "All accounts")];
        let filter = c.filters.get("account");
        let mut selected = filter;
        let mut real: Vec<_> = self.accounts.iter().filter(|a| !a.is_virtual).collect();
        real.sort_by_key(|a| &a.name);
        for account in real {
            if account.path == filter || account.id == filter {
                selected = &account.id;
            }
            let suffix = if account.closed_at.is_some() {
                " (closed)"
            } else {
                ""
            };
            accounts.push(Opt::new(
                account.id.clone(),
                format!("{}{suffix}", account.name),
            ));
        }
        if !selected.is_empty() && !accounts.iter().any(|a| a.value == selected) {
            accounts.push(Opt::new(selected, selected.to_string()));
        }
        c.account.sync(accounts, selected, window, cx);
        c.category
            .sync(c.categories.clone(), c.filters.get("category"), window, cx);
        let review_label = match c.review_count {
            Some(n) if n > 0 => format!("Needs review {n}"),
            _ => "Needs review".into(),
        };
        let review = c.filters.get("needs_review") == "true";
        let posting_on = !c.posting.read(cx).filter().is_empty();
        let payee = c.filters.get("payee").to_string();
        let any = c.filters.0.iter().any(|(k, v)| k != "q" && !v.is_empty()) || posting_on;
        let d = div()
            .id("transactions-filters")
            .role(Role::Toolbar)
            .aria_label("Filters")
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .child(div().w(px(175.)).child(c.account.element(
                "transactions-account",
                "Account",
                false,
            )))
            // The posting-account filter, while one is applied (a link from Spending).
            .when(posting_on, |d| d.child(c.posting.clone()))
            .child(div().w(px(180.)).child(c.category.element(
                "transactions-category",
                "Category",
                false,
            )))
            .child(div().w(px(145.)).child(c.status.element(
                "transactions-status",
                "Transaction status",
                false,
            )))
            .child(c.dates.clone())
            .child(tag(
                "transactions-review",
                controls::toggle_chip("transactions-review", review_label, review)
                    .tooltip("A bank transaction with no category, or a reconciliation adjustment nobody has explained or accepted.")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.set_filter("needs_review", if review { "" } else { "true" }, cx)
                    })),
            ))
            .when(!payee.is_empty(), |d| {
                d.child(tag(
                    "transactions-payee",
                    controls::toggle_chip(
                        "transactions-payee",
                        format!("Payee: {payee} ✕"),
                        true,
                    )
                    .accessibility_label(format!("Clear the payee filter {payee}"))
                    .on_click(cx.listener(|this, _, _, cx| this.set_filter("payee", "", cx))),
                ))
            })
            .when(any, |d| {
                d.child(tag(
                    "reset-transactions",
                    controls::button("reset-transactions", "Clear filters", Kind::Quiet)
                        .on_click(cx.listener(|this, _, w, cx| this.clear_filters(w, cx))),
                ))
            });
        Some(d.into_any_element())
    }
}

impl SearchPage {
    pub(super) fn review_count(&mut self, cx: &mut Context<Self>) {
        let Some(c) = &mut self.controls else { return };
        let path = c.filters.review_path();
        if self.backend.is_none() || c.review_scope == path {
            return;
        }
        c.review_scope = path.clone();
        c.review_count = None;
        if self.backend.as_ref().is_some_and(Backend::is_synthetic) {
            self.get(path.clone(), cx, move |p, result, cx| {
                if let Some(c) = &mut p.controls
                    && c.review_scope == path
                {
                    c.review_count = result.ok().and_then(|v| v["total"].as_u64());
                    cx.notify();
                }
            });
        } else {
            let (path, query) = crate::reads::split(&path);
            c.review_sub = Some(live::subscribe(cx, "transaction-reviews", &path, query));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn presets_keep_both_ends_inclusive_across_years_and_leap_days() {
        let january = ranges(parse("2026-01-02").unwrap());
        assert_eq!(
            january[1],
            ("Month to date", "2026-01-01".into(), "2026-01-02".into())
        );
        assert_eq!(
            january[2],
            ("Last month", "2025-12-01".into(), "2025-12-31".into())
        );
        let march = ranges(parse("2024-03-01").unwrap());
        assert_eq!(
            march[2],
            ("Last month", "2024-02-01".into(), "2024-02-29".into())
        );
        assert_eq!(
            march[3],
            ("Last 30 days", "2024-02-01".into(), "2024-03-01".into())
        );
    }
}
