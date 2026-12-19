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

/// What a result row shows: the register's row view, seen from the row's own account.
pub fn row_view(t: &Tx, names: &Names, currency: &str) -> RowView {
    let account_path = t.account_path.clone().unwrap_or_default();
    rows::view(
        t,
        &rows::Context {
            account_path: &account_path,
            currency,
            names: Some(names),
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
        let v = row_view(&prepare(&t), &names, "USD");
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
        let v = row_view(&t, &names, "USD");
        let said = spoken(&t, &v, &names);
        assert!(said.starts_with("Contoso Coffee"), "{said}");
        assert!(said.contains("in Everyday Checking"), "{said}");
        assert!(said.contains("Dining"), "{said}");
    }
}
