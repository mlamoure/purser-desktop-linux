//! What a selection of transactions adds up to (server #1590), the UI-free part: the request
//! (`POST /transactions/selection/totals`), its answer and the words. The server counts and
//! adds; the app shows the figures it sent. `pages::selection_total` asks and draws.

use crate::bills::{Failure, with_query};
use crate::money::Amount;
use crate::net::NetError;
use serde::Deserialize;
use serde_json::{Value, json};

/// Why some selected rows are not in the total.
pub const NOT_ADDED: &str = "Void transactions and ones with no amount are not added.";

/// Copy, when Select All took rows the list has not read.
pub const NOT_COPIED: &str =
    "Not copied: the list has not read every selected transaction. Filter it to fewer first.";

/// `SelectionTotalsOut`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct Totals {
    pub totals: Vec<CurrencyTotal>,
    #[serde(default)]
    pub without_amount: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct CurrencyTotal {
    pub currency: String,
    pub total: String,
}

impl Totals {
    /// One entry per currency, as amounts read here: `-$418.20`, `€30.00`.
    pub fn amounts(&self) -> Vec<String> {
        self.each(|a, currency| a.display_in(currency))
    }

    pub fn spoken(&self) -> Vec<String> {
        self.each(|a, currency| a.spoken_in(currency))
    }

    fn each(&self, f: impl Fn(&Amount, &str) -> String) -> Vec<String> {
        self.totals
            .iter()
            .map(|t| match Amount::parse(&t.total) {
                Some(a) => f(&a, &t.currency),
                None => format!("{} {}", t.total, t.currency),
            })
            .collect()
    }

    /// "2 not added".
    pub fn not_added(&self) -> Option<String> {
        (self.without_amount > 0).then(|| format!("{} not added", self.without_amount))
    }
}

/// The rows selected: the ones in `ids`, or with `all` every row the list's filters match but
/// those (the web's Select All, then rows taken out again).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Picked {
    pub all: bool,
    pub ids: Vec<String>,
}

impl Picked {
    pub fn is_empty(&self) -> bool {
        !self.all && self.ids.is_empty()
    }

    pub fn has(&self, id: &str) -> bool {
        self.all != self.ids.iter().any(|x| x == id)
    }

    pub fn set(&mut self, id: &str, on: bool) {
        if self.has(id) == on {
            return;
        }
        if on == self.all {
            self.ids.retain(|x| x != id);
        } else {
            self.ids.push(id.to_string());
        }
    }

    pub fn clear(&mut self) {
        *self = Picked::default();
    }
}

/// The request for `picked` in a list read with `query` (`GET /transactions`'s, its page and
/// its order left out here). Rows chosen one by one are sent by id, with the list's account only (it signs a
/// transfer by its side there); every row, as the filters, never as thousands of ids.
pub fn request(picked: &Picked, query: &[(String, String)]) -> (String, Value) {
    let pairs: Vec<(&str, &str)> = query
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .filter(|(k, v)| match picked.all {
            true => !matches!(*k, "limit" | "offset" | "sort" | "direction"),
            false => *k == "account" && !v.is_empty(),
        })
        .collect();
    let path = "/transactions/selection/totals";
    let path = if pairs.is_empty() {
        path.to_string()
    } else {
        with_query(path, &pairs)
    };
    let body = if picked.all {
        json!({ "excluded_ids": picked.ids })
    } else {
        json!({ "transaction_ids": picked.ids })
    };
    (path, body)
}

/// The answer read. `Ok(None)`: a server that does not have the route yet, which shows the
/// count alone.
pub fn read(answer: Result<Value, Failure>) -> Result<Option<Totals>, Failure> {
    match answer {
        Ok(v) => serde_json::from_value(v).map(Some).map_err(|e| Failure {
            words: "Purser could not read the server's answer.".into(),
            net: Some(std::sync::Arc::new(NetError::Other(e.to_string()))),
        }),
        Err(f) if no_route(&f) => Ok(None),
        Err(f) => Err(f),
    }
}

/// The router's own refusal, not the route's "transaction … not found".
fn no_route(f: &Failure) -> bool {
    matches!(f.net.as_deref(), Some(NetError::Status(405, _)))
        || matches!(f.net.as_deref(), Some(NetError::Status(404, body)) if body.contains("Not Found"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn refused(status: u16, detail: &str) -> Failure {
        Failure {
            words: detail.into(),
            net: Some(Arc::new(NetError::Status(status, detail.into()))),
        }
    }

    #[test]
    fn the_request_is_the_rows_and_the_account_only() {
        let query = crate::search::query("coffee", 200, 200);
        let mut picked = Picked::default();
        picked.set("a", true);
        picked.set("b", true);
        let (path, body) = request(&picked, &query);
        assert_eq!(path, "/transactions/selection/totals", "no filter with ids");
        assert_eq!(body, json!({"transaction_ids": ["a", "b"]}));
        let register = crate::register::views::Filters::default().query("acc_1", "", 0, 50);
        let (path, _) = request(&picked, &register);
        assert_eq!(path, "/transactions/selection/totals?account=acc_1");
    }

    #[test]
    fn every_row_is_the_lists_filters_and_the_rows_taken_out() {
        let mut picked = Picked {
            all: true,
            ids: Vec::new(),
        };
        assert!(picked.has("a"));
        picked.set("a", false);
        picked.set("a", false);
        assert!(!picked.has("a") && picked.has("b"));
        let (path, body) = request(&picked, &crate::search::query("coffee", 200, 200));
        assert_eq!(
            path,
            "/transactions/selection/totals?status=pending&status=posted&status=unmatched&q=coffee"
        );
        assert_eq!(body, json!({"excluded_ids": ["a"]}));
        picked.set("a", true);
        assert_eq!(picked.ids, Vec::<String>::new());
    }

    #[test]
    fn two_currencies_show_both_as_the_server_sent_them() {
        let t = read(Ok(json!({"count": 12, "without_amount": 2, "totals": [
            {"currency": "EUR", "total": "30.00"}, {"currency": "USD", "total": "-418.20"}]})))
        .unwrap()
        .unwrap();
        assert_eq!(t.amounts(), ["€30.00", "-$418.20"]);
        assert_eq!(t.spoken(), ["€30.00", "minus $418.20"]);
        assert_eq!(t.not_added().as_deref(), Some("2 not added"));
        let none = read(Ok(json!({"count": 1, "without_amount": 0, "totals": []})));
        assert_eq!(none.unwrap().unwrap().not_added(), None);
    }

    #[test]
    fn an_older_server_has_no_total_and_a_refusal_is_said() {
        assert_eq!(read(Err(refused(404, "Not Found"))).unwrap(), None);
        assert_eq!(read(Err(refused(405, "Method Not Allowed"))).unwrap(), None);
        assert!(read(Err(refused(404, "transaction 1 not found"))).is_err());
        assert!(read(Err(refused(500, ""))).is_err());
        assert!(read(Ok(json!({"detail": "?"}))).is_err());
    }
}
