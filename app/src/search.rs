//! Search every account (issue #37), the UI-free part: the read the web's transaction search
//! uses (`GET /transactions` without an account, as the web's Transactions page sends it), how
//! a row read across every account is shown, and the page's words. The page is
//! `pages/search.rs`.
//!
//! - **The read** is the web's: the All activity statuses (pending, posted and the entries still
//!   waiting for their bank row), `q`, `limit` and `offset`. The page
//!   reads it a page (200 rows) at a time as rows come into view, as the register does (L46).
//! - **Across accounts** (the web's `acrossAccountsRow`): a transfer is listed under its
//!   outgoing account with its amount as money out; every other row is seen from its own account
//!   (`account_path`), whose name is the row's Account column.

use crate::money::Amount;
use crate::register::rows::{self, Names, RowView};
use crate::register::wire::Tx;

/// The statuses the search lists: All activity's (the web's `STATUS_QUERY.all`).
pub const STATUSES: [&str; 3] = ["pending", "posted", "unmatched"];

/// The field's placeholder, the web's.
pub const PLACEHOLDER: &str = "Search payee, bank text, memo…";

/// What the page says before anything is typed.
pub const PROMPT: &str =
    "Type to search the payee, bank text and memo of every account's transactions.";

/// What the page says when nothing matches (the web's words).
pub const NO_MATCH: &str = "No transactions match.";

/// `GET /transactions`'s query for one page of results.
pub fn query(q: &str, offset: usize, limit: usize) -> Vec<(String, String)> {
    let mut pairs: Vec<(String, String)> = STATUSES
        .iter()
        .map(|s| ("status".to_string(), (*s).to_string()))
        .collect();
    pairs.push(("limit".into(), limit.to_string()));
    pairs.push(("offset".into(), offset.to_string()));
    pairs.push(("q".into(), q.trim().to_string()));
    pairs
}

/// The path and query for one page of results.
pub fn path(q: &str, offset: usize, limit: usize) -> String {
    let pairs = query(q, offset, limit);
    let refs: Vec<(&str, &str)> = pairs
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    crate::bills::with_query("/transactions", &refs)
}

/// The agent's view filters for a result (the web's `agentFilters` on its Transactions page).
pub fn agent_filters(q: &str, offset: usize) -> serde_json::Map<String, serde_json::Value> {
    let mut m = serde_json::Map::new();
    m.insert("status".into(), "all".into());
    m.insert("q".into(), q.trim().into());
    if offset > 0 {
        m.insert("offset".into(), offset.into());
    }
    m
}

/// A row as a list across every account shows it: a transfer's amount as money out of the
/// outgoing account it is listed under (`acrossAccountsRow`); every other row as read.
pub fn prepare(t: &Tx) -> Tx {
    let mut t = t.clone();
    let transfer_to = t.is_transfer && t.transfer_account_path.is_some();
    if transfer_to
        && t.split_account_path.is_none()
        && let Some(a) = t.amount.as_deref().and_then(Amount::parse)
        && a.is_positive()
    {
        t.amount = Some(a.negated().decimal());
    }
    t
}

/// What a result row shows: the register's row view, seen from the row's own account (`no_feed`:
/// nothing on that account waits for a bank row).
pub fn row_view(t: &Tx, names: &Names, currency: &str, no_feed: bool) -> RowView {
    let account_path = t.account_path.clone().unwrap_or_default();
    rows::view(
        t,
        &rows::Context {
            account_path: &account_path,
            currency,
            names: Some(names),
            no_feed,
            ..rows::Context::default()
        },
    )
}

/// A result's accessible name: payee, amount, date and cleared state first (the register's
/// order, DESIGN.md §10), then its account, its category and its tags.
pub fn spoken(t: &Tx, v: &RowView, names: &Names) -> String {
    let core = t.row(&v.name);
    let mut parts = vec![core.accessible_label()];
    if let Some(path) = t.account_path.as_deref().filter(|p| !p.is_empty()) {
        parts.push(format!("in {}", names.name(path)));
    }
    parts.push(v.category_words(names));
    for tag in &v.tags {
        parts.push(tag.spoken());
    }
    parts.join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_read_is_the_webs() {
        let p = path(" coffee ", 200, 200);
        assert_eq!(
            p,
            "/transactions?status=pending&status=posted&status=unmatched&limit=200&offset=200&q=coffee"
        );
        assert!(!p.contains("account="), "every account");
    }

    #[test]
    fn a_transfer_is_money_out_of_its_outgoing_account() {
        let t = Tx {
            amount: Some("250.00".into()),
            is_transfer: true,
            transfer_account_path: Some("assets.savings".into()),
            account_path: Some("assets.checking".into()),
            ..Tx::default()
        };
        assert_eq!(prepare(&t).amount.as_deref(), Some("-250.00"));
        let plain = Tx {
            amount: Some("250.00".into()),
            ..Tx::default()
        };
        assert_eq!(prepare(&plain).amount.as_deref(), Some("250.00"));
        let names = Names::new([("assets.savings", "Rainy Day Savings")]);
        let v = row_view(&prepare(&t), &names, "USD", false);
        assert_eq!(v.name, "Transfer to Rainy Day Savings");
    }

    #[test]
    fn a_result_is_spoken_with_its_account() {
        let t = Tx {
            id: "t1".into(),
            date: "2026-12-01".into(),
            payee: Some("Contoso Coffee".into()),
            amount: Some("-4.50".into()),
            status: "posted".into(),
            account_path: Some("assets.checking".into()),
            category_path: Some("expenses.food.dining".into()),
            ..Tx::default()
        };
        let names = Names::new([
            ("assets.checking", "Everyday Checking"),
            ("expenses.food.dining", "Dining"),
        ]);
        let v = row_view(&t, &names, "USD", false);
        let said = spoken(&t, &v, &names);
        assert!(said.starts_with("Contoso Coffee"), "{said}");
        assert!(said.contains("in Everyday Checking"), "{said}");
        assert!(said.contains("Dining"), "{said}");
    }
}

/// Transactions and the Spending drill-down share the web's query parameters.
/// Repeated posting filters and a single blank inclusion have distinct meanings.
#[derive(Default, Clone, Debug)]
pub struct Filters(pub Vec<(String, String)>);

impl Filters {
    pub fn parse(encoded: &str) -> Self {
        let mut filters = Self(
            url::form_urlencoded::parse(encoded.as_bytes())
                .filter(|(k, _)| {
                    matches!(
                        k.as_ref(),
                        "account"
                            | "category"
                            | "payee"
                            | "status"
                            | "q"
                            | "start"
                            | "end"
                            | "needs_review"
                            | "include_accounts"
                            | "exclude_accounts"
                            | "include_account_types"
                            | "exclude_account_types"
                    )
                })
                .map(|(k, v)| (k.into_owned(), v.into_owned()))
                .collect(),
        );
        match filters.get("status") {
            "expected" => filters.set("status", "upcoming"),
            "hand_entered" => filters.set("status", "unmatched"),
            "upcoming" | "pending" | "posted" | "unmatched" => {}
            _ => filters.set("status", ""),
        }
        filters
    }
    pub fn get(&self, key: &str) -> &str {
        self.0
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
            .unwrap_or_default()
    }
    pub fn set(&mut self, key: &str, value: &str) {
        self.0.retain(|(k, _)| k != key);
        if !value.is_empty() {
            self.0.push((key.into(), value.into()));
        }
    }
    pub fn has(&self, key: &str, value: &str) -> bool {
        self.0.iter().any(|(k, v)| k == key && v == value)
    }
    pub fn limited(&self, key: &str) -> bool {
        self.0.iter().any(|(k, _)| k == key)
    }
    pub fn toggle_limit(&mut self, key: &str) {
        if self.limited(key) {
            self.set(key, "");
        } else {
            self.0.push((key.into(), String::new()));
        }
    }
    pub fn toggle_posting(&mut self, key: &str, value: &str) {
        let selected = self.has(key, value);
        self.0
            .retain(|(k, v)| k != key || (!v.is_empty() && v != value));
        if !selected {
            self.0.push((key.into(), value.into()));
        } else if key.starts_with("include_") && !self.limited(key) {
            // A blank inclusion means match no accounts. Omitting it would match all.
            self.0.push((key.into(), String::new()));
        }
    }
    pub fn review_path(&self) -> String {
        let mut query = url::form_urlencoded::Serializer::new(String::new());
        for (k, v) in &self.0 {
            if k == "account" || k.starts_with("include_") || k.starts_with("exclude_") {
                query.append_pair(k, v);
            }
        }
        query
            .append_pair("status", "pending")
            .append_pair("status", "posted")
            .append_pair("needs_review", "true")
            .append_pair("limit", "1");
        format!("/transactions?{}", query.finish())
    }
    pub fn prepare(&self, tx: &Tx) -> Tx {
        if self.get("account").is_empty() {
            prepare(tx)
        } else {
            tx.clone()
        }
    }
    pub fn encode(&self) -> String {
        url::form_urlencoded::Serializer::new(String::new())
            .extend_pairs(&self.0)
            .finish()
    }
    pub fn pairs(&self, offset: usize, limit: usize) -> Vec<(String, String)> {
        let mut pairs = self.0.clone();
        if matches!(self.get("status"), "" | "all") {
            pairs.retain(|(k, _)| k != "status");
            pairs.extend(STATUSES.map(|s| ("status".to_string(), s.into())));
        }
        pairs.push(("limit".into(), limit.to_string()));
        pairs.push(("offset".into(), offset.to_string()));
        pairs
    }
    pub fn agent(&self) -> serde_json::Map<String, serde_json::Value> {
        use serde_json::Value;
        let mut m = serde_json::Map::new();
        m.insert("status".into(), "all".into());
        for (key, value) in &self.0 {
            if key.starts_with("include_") || key.starts_with("exclude_") {
                if let Value::Array(a) =
                    m.entry(key.clone()).or_insert_with(|| Value::Array(vec![]))
                {
                    a.push(value.clone().into());
                }
            } else if key == "needs_review" {
                m.insert(key.clone(), (value == "true").into());
            } else {
                m.insert(key.clone(), value.clone().into());
            }
        }
        m
    }
}

#[cfg(test)]
mod filters_tests {
    use super::*;
    #[test]
    fn account_scope_preserves_an_incoming_transfer_sign() {
        let tx = Tx {
            is_transfer: true,
            transfer_account_path: Some("other".into()),
            amount: Some("14.00".into()),
            ..Default::default()
        };
        assert_eq!(
            Filters::parse("account=checking").prepare(&tx).amount,
            tx.amount
        );
        assert!(
            Filters::default()
                .prepare(&tx)
                .amount
                .unwrap()
                .starts_with('-')
        );
    }
    #[test]
    fn posting_membership_preserves_empty_inclusion_and_review_scope() {
        let mut f = Filters::parse("q=coffee&account=checking&start=2022-02-09&status=expected");
        assert_eq!(f.get("status"), "upcoming");
        assert_eq!(
            Filters::parse("status=hand_entered").get("status"),
            "unmatched"
        );
        f.toggle_limit("include_accounts");
        assert!(f.has("include_accounts", ""));
        f.toggle_posting("include_accounts", "one");
        f.toggle_posting("include_accounts", "two");
        assert_eq!(
            f.review_path(),
            "/transactions?account=checking&include_accounts=one&include_accounts=two&status=pending&status=posted&needs_review=true&limit=1"
        );
        for v in ["one", "two"] {
            f.toggle_posting("include_accounts", v);
        }
        assert!(f.has("include_accounts", ""));
        f.toggle_limit("include_accounts");
        assert!(!f.limited("include_accounts"));
        f.toggle_posting("exclude_accounts", "one");
        f.toggle_posting("exclude_accounts", "one");
        assert!(!f.limited("exclude_accounts"));
    }
    #[test]
    fn spending_scope_survives_paging_and_changing_status() {
        let mut f = Filters::parse(
            "payee=A%26B&include_accounts=1&include_accounts=2&exclude_account_types=&offset=700",
        );
        assert_eq!(f.get("payee"), "A&B");
        assert_eq!(
            f.pairs(0, 200)
                .iter()
                .filter(|(k, _)| k == "status")
                .count(),
            3
        );
        f.set("status", "posted");
        let f = Filters::parse(&f.encode());
        assert_eq!(f.agent()["include_accounts"], serde_json::json!(["1", "2"]));
        assert_eq!(f.agent()["exclude_account_types"], serde_json::json!([""]));
        assert_eq!(
            f.pairs(200, 200)
                .iter()
                .filter(|(k, _)| k == "offset" || k == "status")
                .count(),
            2
        );
    }
}
