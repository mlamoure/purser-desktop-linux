//! Completing a payee as it is typed (server #1591), the UI-free part: the read
//! (`GET /payees`), where a form reads it from ([`Source`]) and the synthetic stand-in's answer.
//! The field is `kit::payee_field`.
//!
//! The server orders the payees: those used in the form's account first, then names that start
//! with the text, then the most used. A server without the route (an older release) answers an
//! error, and the field is then a plain text field.

use crate::bills::with_query;
use async_channel::Receiver;
use serde::Deserialize;
use serde_json::{Value, json};
use std::rc::Rc;

/// The payees a field lists at most (the web's).
pub const SHOWN: usize = 8;

/// One payee the ledger has.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct Payee {
    pub payee: String,
    /// The category last chosen for it in the account asked about.
    #[serde(default)]
    pub category: Option<String>,
}

/// The read for what is typed; `account` is the form's, by id or path (empty: every account).
pub fn path(q: &str, account: &str) -> String {
    let limit = SHOWN.to_string();
    let mut pairs = vec![("q", q.trim()), ("limit", limit.as_str())];
    if !account.is_empty() {
        pairs.push(("account", account));
    }
    with_query("/payees", &pairs)
}

/// The payees of an answer; none when it is not one.
pub fn parse(answer: &Value) -> Vec<Payee> {
    serde_json::from_value(answer["items"].clone()).unwrap_or_default()
}

type Read = dyn Fn(String) -> Receiver<Option<Value>>;

/// Where a payee field reads from: the backend of the page it is on. A failed read is `None`.
#[derive(Clone)]
pub struct Source(Rc<Read>);

impl Source {
    /// The page's backend; a page without one yet lists nothing.
    pub fn of(backend: Option<impl Into<Source>>) -> Self {
        backend.map_or_else(|| Source(Rc::new(|_| at_once(async { None }))), Into::into)
    }

    pub fn read(&self, path: String) -> Receiver<Option<Value>> {
        (self.0)(path)
    }
}

/// The answer of a stand-in: at once, so an in-process test never races a thread.
fn at_once(answer: impl std::future::Future<Output = Option<Value>>) -> Receiver<Option<Value>> {
    let (tx, rx) = async_channel::bounded(1);
    let _ = tx.try_send(futures::executor::block_on(answer));
    rx
}

impl From<crate::register::Backend> for Source {
    fn from(backend: crate::register::Backend) -> Self {
        Source(Rc::new(move |path| {
            let b = backend.clone();
            let synthetic = b.is_synthetic();
            let answer = async move { b.send("GET", path, None).await.ok() };
            if synthetic {
                at_once(answer)
            } else {
                crate::net::spawn(answer)
            }
        }))
    }
}

impl From<crate::bills::Backend> for Source {
    fn from(backend: crate::bills::Backend) -> Self {
        Source(Rc::new(move |path| {
            let b = backend.clone();
            let synthetic = matches!(b, crate::bills::Backend::Synthetic(_));
            let answer = async move { b.send("GET", path, None).await.ok() };
            if synthetic {
                at_once(answer)
            } else {
                crate::net::spawn(answer)
            }
        }))
    }
}

impl From<crate::attention::Backend> for Source {
    fn from(backend: crate::attention::Backend) -> Self {
        Source(Rc::new(move |path| {
            let b = backend.clone();
            backend.run(async move { b.read(path, Vec::new(), None).await.ok() })
        }))
    }
}

/// The synthetic ledger's payees, the most used first, with the category last chosen for each.
const SYNTHETIC: [(&str, Option<&str>); 9] = [
    ("Contoso Coffee", Some("expenses.food.dining")),
    ("Northwind Grocers", Some("expenses.food.groceries")),
    ("Fabrikam Fuel", Some("expenses.auto")),
    ("Litware Books", Some("expenses.shopping")),
    ("Lucerne Utilities", Some("expenses.utilities")),
    ("Example Corp Payroll", Some("income.salary")),
    ("Fourth Coffee", None),
    ("Coho Winery", Some("expenses.food.dining")),
    ("Consolidated Messenger", None),
];

/// The stand-in's answer to `/payees?{query}`, in the server's shape.
pub fn synthetic(query: &str) -> Value {
    let get = |key: &str| {
        url::form_urlencoded::parse(query.as_bytes())
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.into_owned())
    };
    let q = get("q").unwrap_or_default().to_lowercase();
    let limit = get("limit").and_then(|l| l.parse().ok()).unwrap_or(SHOWN);
    let with_account = get("account").is_some();
    let matches = |name: &str| {
        let name = name.to_lowercase();
        name.starts_with(&q) || name.split(' ').any(|word| word.starts_with(&q))
    };
    let mut found: Vec<_> = SYNTHETIC.iter().filter(|(name, _)| matches(name)).collect();
    found.sort_by_key(|(name, _)| !name.to_lowercase().starts_with(&q));
    let items: Vec<Value> = found
        .into_iter()
        .take(limit)
        .map(|(name, category)| {
            json!({"payee": name, "count": 12, "last_used": "2026-12-01",
                "category": category.filter(|_| with_account)})
        })
        .collect();
    json!({ "items": items })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_read_names_the_text_and_the_account() {
        assert_eq!(
            path(" corner s ", "acc_1"),
            "/payees?q=corner+s&limit=8&account=acc_1"
        );
        assert_eq!(path("co", ""), "/payees?q=co&limit=8", "no account asked");
    }

    #[test]
    fn an_answer_is_read_and_anything_else_lists_nothing() {
        let answer = json!({"items": [
            {"payee": "Corner Cafe", "count": 4, "last_used": "2026-11-02", "category": "expenses.dining"},
            {"payee": "Corner Store", "count": 1, "last_used": "2026-11-01", "category": null}]});
        let found = parse(&answer);
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].category.as_deref(), Some("expenses.dining"));
        assert_eq!(found[1].category, None);
        assert!(parse(&json!({"detail": "Not Found"})).is_empty());
    }

    #[test]
    fn the_stand_in_matches_word_starts_and_answers_a_category_only_for_an_account() {
        let found = parse(&synthetic("q=co&limit=8&account=syn-checking"));
        let names: Vec<_> = found.iter().map(|p| p.payee.as_str()).collect();
        assert_eq!(
            names,
            [
                "Contoso Coffee",
                "Coho Winery",
                "Consolidated Messenger",
                "Example Corp Payroll",
                "Fourth Coffee"
            ]
        );
        assert!(found[0].category.is_some());
        assert!(parse(&synthetic("q=con"))[0].category.is_none());
    }
}
