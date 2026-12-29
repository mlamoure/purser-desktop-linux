//! An in-memory stand-in for the server's register routes, for running without a server
//! (`PURSER_SYNTHETIC`) and for the in-process walkthroughs. It answers the same requests
//! (method, path, JSON body) as the server, so the page has one code path.
//!
//! The rows are the spike's synthetic register (`data::synthetic_row`: the first account has
//! `rows` of them, every other account 200), with their categories and running balances, and a
//! few rows the views need: a manual entry waiting for the bank (Not cleared), a scheduled
//! occurrence (Upcoming), a row with no category (Needs review). Writes change the rows held
//! here; everything is synthetic.

mod reconcile;

use super::wire::{Tx, TxPage};
use crate::data;
use crate::model::synthetic_api_accounts;
use serde_json::{Value, json};
use std::collections::HashMap;

/// The synthetic ledger's today.
pub const TODAY: &str = "2026-12-13";

const CATEGORIES: [(&str, &str); 10] = [
    ("expenses", "Expenses"),
    ("expenses.food", "Food & drink"),
    ("expenses.food.groceries", "Groceries"),
    ("expenses.food.dining", "Dining"),
    ("expenses.auto", "Auto"),
    ("expenses.shopping", "Shopping"),
    ("expenses.utilities", "Utilities"),
    // A long name, as a transfer's "Transfer from <account>" can be: it must end in an
    // ellipsis in its column, not run into the amount (#49).
    (
        "expenses.appliance_plan",
        "Extended household appliance service and maintenance plan",
    ),
    ("income", "Income"),
    ("income.salary", "Salary & wages"),
];

fn category_of(payee: &str) -> &'static str {
    match payee {
        "Northwind Grocers" => "expenses.food.groceries",
        "Contoso Coffee" => "expenses.food.dining",
        "Fabrikam Fuel" => "expenses.auto",
        "Litware Books" => "expenses.shopping",
        "Example Corp Payroll" => "income.salary",
        _ => "expenses.utilities",
    }
}

/// One account's rows: the newest first.
struct Ledger {
    rows: Vec<Tx>,
    /// The bank row a match is proposed for (`/matching/proposed`).
    matched: Option<String>,
}

pub struct Synthetic {
    /// Rows of the first account.
    pub first_rows: usize,
    ledgers: HashMap<String, Ledger>,
    next: u64,
    /// The accounts made favorites.
    favorites: std::collections::HashSet<String>,
    /// Lists sort (server #1589); off, it is a server of the release before.
    pub sorts: bool,
    /// The bank texts added to schedules, (schedule, text), in order.
    pub bank_texts: Vec<(String, String)>,
    /// What the server says when it refuses to add one.
    pub refuse_bank_text: Option<String>,
    /// Adding a bank text is answered this much later.
    pub slow_bank_text: Option<std::time::Duration>,
    /// The first account's online balance, and whether the bank counts its pendings in it.
    pub online_balance: String,
    pub includes_pending: bool,
    /// A server of the release before the not-cleared list (server #1612).
    pub before_reconcile_list: bool,
    /// A server of the release before clearing marks without a bank feed (server #1665): those
    /// accounts have no figures, no marks and nothing to reconcile by ticking.
    pub marks_need_a_feed: bool,
    /// The account's last reconcile, by account id (`last_reconciled_on`).
    pub last_reconciled: HashMap<String, String>,
    /// The bodies of the reconcile requests, in order.
    pub reconciles: Vec<Value>,
    /// How long a reconcile's answer takes (tests).
    pub slow_reconcile: Option<std::time::Duration>,
    /// What finished reconciles posted, in units.
    reconciled: i128,
    /// The requests answered, "METHOD path", the most recent [`LOGGED`] (the in-process tests
    /// count reads).
    pub requests: std::collections::VecDeque<String>,
}

/// Requests [`Synthetic::requests`] remembers.
pub const LOGGED: usize = 1000;

impl Synthetic {
    pub fn new(first_rows: usize) -> Self {
        Synthetic {
            first_rows,
            ledgers: HashMap::new(),
            next: 0,
            favorites: Default::default(),
            sorts: true,
            bank_texts: Vec::new(),
            refuse_bank_text: None,
            slow_bank_text: None,
            online_balance: "4250.55".into(),
            includes_pending: true,
            before_reconcile_list: false,
            marks_need_a_feed: false,
            last_reconciled: HashMap::new(),
            reconciles: Vec::new(),
            slow_reconcile: None,
            reconciled: 0,
            requests: Default::default(),
        }
    }

    fn account(&self, id_or_path: &str) -> Option<crate::model::ApiAccount> {
        synthetic_api_accounts()
            .into_iter()
            .find(|a| a.id == id_or_path || a.path == id_or_path)
    }

    fn ledger(&mut self, account_id: &str) -> &mut Ledger {
        // An unknown account (or one named by its path) is never the first: its rows have ids
        // of their own, so a write never lands on a twin of the first account's row.
        let accounts = synthetic_api_accounts();
        let k = accounts
            .iter()
            .position(|a| a.id == account_id)
            .unwrap_or(accounts.len());
        let first = k == 0;
        let n = if first { self.first_rows } else { 200 };
        let path = self.account(account_id).map(|a| a.path).unwrap_or_default();
        let by_hand = self.by_hand(account_id);
        self.ledgers
            .entry(account_id.to_string())
            .or_insert_with(|| {
                let mut ledger = Ledger::new(n, k, &path);
                if !first {
                    ledger.without_a_feed(by_hand);
                }
                ledger
            })
    }

    /// The account has no bank feed and its transactions are cleared by hand.
    fn by_hand(&self, id: &str) -> bool {
        !self.marks_need_a_feed
            && !has_feed(id)
            && self
                .account(id)
                .is_some_and(|a| a.closed_at.is_none() && super::wire::clears(&a.account_type))
    }

    /// Put `n` not-cleared manual transactions on `account_id`, newest first, one a day.
    #[cfg(test)]
    pub(crate) fn enter_by_hand(&mut self, account_id: &str, n: usize) {
        let path = self.account(account_id).map(|a| a.path).unwrap_or_default();
        let last = crate::bills::dates::parse(TODAY).unwrap_or(0);
        let rows = (0..n).map(|i| {
            let date = crate::bills::dates::iso(last - i as i64);
            Tx {
                id: format!("5e5e0000-0000-4000-9000-{i:012x}"),
                payee: Some(format!("Corner Market {i}")),
                memo: (i % 3 == 0).then(|| "Weekly shop".into()),
                amount: Some("-10.00".into()),
                status: "pending".into(),
                origin: "human".into(),
                clearing_status: Some("not_cleared".into()),
                clearing_date: Some(date.clone()),
                date,
                account_path: Some(path.clone()),
                ..Tx::default()
            }
        });
        self.ledger(account_id).rows = rows.collect();
    }

    /// A read across every account (the search, issue #37): every ledger's matching rows,
    /// newest first as the server lists them (date, then id, descending).
    fn across(&mut self, f: &Filter) -> Vec<Tx> {
        let ids: Vec<String> = synthetic_api_accounts().into_iter().map(|a| a.id).collect();
        let mut rows: Vec<Tx> = Vec::new();
        for id in ids {
            let ledger = self.ledger(&id);
            rows.extend(ledger.rows.iter().filter(|t| ledger.matches(t, f)).cloned());
        }
        rows.sort_by(|a, b| b.date.cmp(&a.date).then_with(|| b.id.cmp(&a.id)));
        rows
    }

    /// One request, as the server answers it; an error is (status, detail).
    pub fn handle(
        &mut self,
        method: &str,
        path: &str,
        body: Option<&Value>,
    ) -> Result<Value, (u16, String)> {
        if self.requests.len() == LOGGED {
            self.requests.pop_front();
        }
        self.requests.push_back(format!("{method} {path}"));
        let (route, query) = path.split_once('?').unwrap_or((path, ""));
        let q: Vec<(String, String)> = url::form_urlencoded::parse(query.as_bytes())
            .into_owned()
            .collect();
        let get = |k: &str| q.iter().find(|(key, _)| key == k).map(|(_, v)| v.as_str());
        let parts: Vec<&str> = route.trim_matches('/').split('/').collect();
        let body = body.cloned().unwrap_or(Value::Null);
        match (method, parts.as_slice()) {
            ("GET", ["matching", "transfer-partners"]) => Ok(json!({"rows":[],"window_days":3})),
            ("POST", ["matching", "link-preview"]) => Ok(
                json!({"rule":{"sentence":"Link these automatically."},"repeats":false,"earlier":0,"later":0}),
            ),
            ("GET", ["payees"]) => Ok(crate::payees::synthetic(query)),
            ("GET", ["clock"]) => Ok(json!({"ledger_today": TODAY, "timezone": "UTC"})),
            ("GET", ["categorize", "status"]) => Ok(json!({"configured": false})),
            ("GET", ["categories"]) => Ok(Value::Array(
                CATEGORIES
                    .iter()
                    .map(
                        |(p, n)| json!({"id": p, "name": n, "path": p, "type": "category_expense"}),
                    )
                    .collect(),
            )),
            ("GET", ["accounts"]) => Ok(Value::Array(
                synthetic_api_accounts()
                    .into_iter()
                    .map(|a| {
                        json!({"id": a.id, "name": a.name, "path": a.path, "type": a.account_type,
                            "closed_at": a.closed_at, "hidden_at": a.hidden_at,
                            "connection_id": has_feed(&a.id).then_some("syn-conn"),
                            "feed_provider": has_feed(&a.id).then_some("simplefin")})
                    })
                    .collect(),
            )),
            ("GET", ["accounts", id]) => self.detail(id),
            ("GET", ["accounts", id, "not-cleared"]) => self.not_cleared(id, get("as_of")),
            ("POST", ["accounts", id, "reconcile"]) => self.reconcile(id, &body),
            // The star on the account page (server #1580).
            ("PATCH", ["accounts", id]) if body["favorite"].is_boolean() => {
                if body["favorite"] == true {
                    self.favorites.insert(id.to_string());
                } else {
                    self.favorites.remove(*id);
                }
                self.detail(id)
            }
            ("GET", ["connections"]) => Ok(json!([{"id": "syn-conn", "provider": "simplefin",
                "status": "active", "last_fetch_at": "2026-12-13T08:00:00Z", "fetches_today": 1}])),
            ("POST", ["connections", _, "sync"]) => Ok(
                json!({"raw_fetch_id": "00000000-0000-4000-8000-000000000000",
                "imported": 0, "skipped": 0, "unmapped_accounts": 0, "voided_pendings": 0, "errors": [],
                "accounts": [], "issues": []}),
            ),
            // A row's pairs over its whole history (Find transfer…, purser#1491): one, to the
            // savings account, for any bank row asked about.
            ("GET", ["matching", "transfer-candidates"]) => {
                let Some(id) = get("transaction") else {
                    return Ok(json!([]));
                };
                let row = self.find(id).cloned();
                Ok(match row {
                    Some(r) => json!([{"outgoing_id": r.id, "incoming_id": "syn-savings-pair",
                        "amount": r.amount.unwrap_or_default().trim_start_matches('-'),
                        "date_gap_days": 1, "outgoing_description": r.payee,
                        "incoming_description": "Online transfer from checking",
                        "outgoing_account_name": "Everyday Checking",
                        "incoming_account_name": "Rainy Day Savings",
                        "outgoing_date": r.date, "incoming_date": r.date, "suggestion_id": null}]),
                    None => json!([]),
                })
            }
            // A match proposed for one bank row of the first account (purser#1486).
            ("GET", ["matching", "proposed"]) => {
                let accounts = synthetic_api_accounts();
                let first = accounts.first().map(|a| a.id.clone()).unwrap_or_default();
                let ledger = self.ledger(&first);
                let row = ledger
                    .matched
                    .clone()
                    .and_then(|id| ledger.rows.iter().find(|r| r.id == id).cloned());
                Ok(match row {
                    Some(r) => json!([{"id": "syn-match", "posted_id": r.id,
                        "expected_id": "syn-expected", "expected_payee": r.payee,
                        "expected_amount": r.amount, "expected_date": r.date,
                        "schedule_name": "Monthly gym", "expected_category": r.category_path,
                        "expected_lines": [], "variance": "0.00", "score": 1, "state": "proposed"}]),
                    None => json!([]),
                })
            }
            // The amounts the stand-in's own list gives, added as the server does.
            ("POST", ["transactions", "selection", "totals"]) => {
                let listed = |key: &str| -> Option<Vec<String>> {
                    let ids = body[key].as_array()?.iter().filter_map(Value::as_str);
                    Some(ids.map(String::from).collect())
                };
                let ids = match listed("transaction_ids") {
                    Some(ids) => ids,
                    None => {
                        let out = listed("excluded_ids").unwrap_or_default();
                        let all = self.handle(
                            "GET",
                            &format!("/transactions?{query}&limit=1000000"),
                            None,
                        )?;
                        self.requests.pop_back();
                        let rows = all["items"].as_array().cloned().unwrap_or_default();
                        rows.iter()
                            .filter_map(|t| t["id"].as_str().map(String::from))
                            .filter(|id| !out.contains(id))
                            .collect()
                    }
                };
                let mut totals: std::collections::BTreeMap<String, i128> = Default::default();
                let mut without = 0;
                for id in &ids {
                    let t = self
                        .find(id)
                        .ok_or((404, format!("transaction {id} not found")))?;
                    match t.amount.as_deref().and_then(crate::bills::form::to_units) {
                        Some(units) if t.void.is_none() => {
                            *totals.entry("USD".into()).or_default() += units
                        }
                        _ => without += 1,
                    }
                }
                let totals: Vec<Value> = totals
                    .into_iter()
                    .map(|(currency, units)| {
                        json!({"currency": currency, "total": crate::bills::form::from_units(units)})
                    })
                    .collect();
                Ok(json!({"count": ids.len(), "totals": totals, "without_amount": without}))
            }
            ("GET", ["transactions"]) => {
                // Named by its id or its path, an account has one ledger.
                let account = get("account")
                    .map(|a| self.account(a).map_or_else(|| a.to_string(), |found| found.id));
                let statuses: Vec<&str> = q
                    .iter()
                    .filter(|(k, _)| k == "status")
                    .map(|(_, v)| v.as_str())
                    .collect();
                let filter = Filter {
                    statuses,
                    q: get("q").unwrap_or("").to_lowercase(),
                    start: get("start").unwrap_or("").to_string(),
                    end: get("end").unwrap_or("").to_string(),
                    review: get("needs_review") == Some("true"),
                    voided: get("include_voided") == Some("true"),
                };
                let offset: usize = get("offset").and_then(|v| v.parse().ok()).unwrap_or(0);
                let limit: usize = get("limit").and_then(|v| v.parse().ok()).unwrap_or(50);
                let mut rows = match account {
                    Some(account) => self.ledger(&account).listed(&filter),
                    None => self.across(&filter),
                };
                if self.sorts {
                    sort_rows(&mut rows, get("sort"), get("direction") == Some("asc"));
                }
                let total = rows.len();
                let did_you_mean =
                    (total == 0 && filter.q == "cofee").then(|| "coffee".to_string());
                let page = TxPage {
                    items: rows.into_iter().skip(offset).take(limit).collect(),
                    total,
                    limit,
                    offset,
                    did_you_mean,
                    sorts: self.sorts,
                };
                Ok(serde_json::to_value(page).unwrap_or_default())
            }
            ("GET", ["transactions", id, "history"]) => Ok(json!({
                "transaction_id": id,
                "created": {"at": "2026-12-01T09:00:00Z", "source": "bank_feed", "actor": null,
                    "bank_text": "POS PURCHASE 4417 EXAMPLE STORE",
                    "channel": null, "feed": {"connection": "Example Bank", "provider": "simplefin",
                    "synced_at": "2026-12-01T09:00:00Z"}, "file": null, "purser": null},
                "changes": [], "may_be_incomplete": false, "retention_days": 365,
                "can_open_audit_log": false, "next_cursor": null})),
            ("GET", ["suggestions", id]) => {
                let t = self
                    .ledgers
                    .values()
                    .flat_map(|l| &l.rows)
                    .find(|t| t.split_card_id.as_deref() == Some(*id))
                    .ok_or((404, "No suggestion".into()))?;
                let lines = t
                    .split_card
                    .as_ref()
                    .unwrap()
                    .lines
                    .iter()
                    .map(|l| json!({"target":l.target,"amount":l.amount,"backing_ids":[]}))
                    .collect::<Vec<_>>();
                Ok(
                    json!({"id":id,"draft":{"transaction_id":t.id,"account":t.account_path,"amount":t.amount,"lines":lines}}),
                )
            }
            ("POST", ["suggestions", id, "decide"]) => {
                let t = self
                    .ledgers
                    .values_mut()
                    .flat_map(|l| &mut l.rows)
                    .find(|t| t.split_card_id.as_deref() == Some(*id))
                    .ok_or((404, "No suggestion".into()))?;
                let card = t.split_card.take().unwrap();
                t.split_card_id = None;
                if body["decision"] == "accept" {
                    t.split_brief = card
                        .lines
                        .into_iter()
                        .map(|l| super::wire::SplitBrief {
                            target: l.target,
                            amount: l.amount,
                            unbacked: false,
                        })
                        .collect();
                } else if body["decision"] == "edit_then_accept" {
                    t.split_brief =
                        serde_json::from_value(body["edits"]["lines"].clone()).unwrap_or_default();
                }
                t.split_lines = t.split_brief.len() as u32;
                Ok(json!({}))
            }
            ("GET", ["transactions", id]) => self
                .find(id)
                .map(|t| {
                    let mut v = serde_json::to_value(t).unwrap_or_default();
                    if t.split_lines > 0 {
                        v["split"] = json!({"account_path":t.account_path,"lines":t.split_brief});
                    }
                    v
                })
                .ok_or((404, "Transaction not found".into())),
            ("PUT", ["transactions", id, "cleared"]) => {
                let account = body["account"].as_str().unwrap_or_default();
                let marks = has_feed(account) || self.by_hand(account);
                let t = self
                    .find_mut(id)
                    .ok_or((404, "Transaction not found".into()))?;
                let cleared = body["cleared"]
                    .as_bool()
                    .ok_or((422, "Expected a clearing mark".into()))?;
                if !marks
                    || super::rows::clearing_action(t)
                        != Some(super::rows::Action::SetCleared(cleared))
                {
                    return Err((422, "This side cannot be marked".into()));
                }
                t.clearing_marked = cleared;
                // The mark changes clearing only: a manual transaction still waits for its bank
                // transaction and keeps its `unmatched` answer.
                t.clearing_status = Some(if cleared { "cleared" } else { "not_cleared" }.into());
                Ok(json!({"cleared": cleared}))
            }
            ("PATCH", ["transactions", id]) => {
                let t = self
                    .find_mut(id)
                    .ok_or((404, "Transaction not found".into()))?;
                if let Some(c) = body.get("category").and_then(Value::as_str) {
                    match c.strip_prefix('[').and_then(|v| v.strip_suffix(']')) {
                        Some(acct) => {
                            t.is_transfer = true;
                            t.transfer_account_path = Some(acct.into());
                            t.category_path = None;
                        }
                        None => {
                            t.is_transfer = false;
                            t.category_path = Some(c.into());
                        }
                    }
                    t.needs_review = false;
                    t.review_reason = None;
                    t.category_source = Some("person".into());
                }
                let mut suggestion = Value::Null;
                if body.get("securities_trade").and_then(Value::as_bool) == Some(true) {
                    t.securities_trade = true;
                    t.category_path = None;
                    // A rule for rows like it is proposed (#591).
                    suggestion = json!("5e5e0000-0000-4000-8000-00000000ru1e");
                }
                // A manual write takes `memo`; the server refuses `description` (purser#1487).
                if body.get("description").is_some() {
                    return Err((422, "description: a manual write takes memo".into()));
                }
                for k in ["payee", "memo", "date", "amount"] {
                    if let Some(v) = body.get(k).and_then(Value::as_str) {
                        match k {
                            "payee" => t.payee = Some(v.into()),
                            "memo" => t.memo = Some(v.into()).filter(|m: &String| !m.is_empty()),
                            "date" => t.date = v.into(),
                            _ => t.amount = Some(v.into()),
                        }
                    }
                }
                let mut out = serde_json::to_value(&*t).unwrap_or_default();
                out["suggestion_id"] = suggestion;
                Ok(out)
            }
            ("POST", ["transactions"]) => {
                let account = body
                    .get("account")
                    .and_then(Value::as_str)
                    .and_then(|a| self.account(a))
                    .ok_or((422, "account: not found".into()))?;
                self.next += 1;
                let (fed, marks) = (has_feed(&account.id), self.by_hand(&account.id));
                let id = format!("{:08x}-add0-4000-8000-{:012x}", 0, self.next);
                let s = |k: &str| body.get(k).and_then(Value::as_str).map(String::from);
                if body.get("description").is_some() {
                    return Err((422, "description: a manual write takes memo".into()));
                }
                // "[account path]" is a transfer, as the server takes it.
                let category = s("category");
                let other = category
                    .as_deref()
                    .and_then(|c| c.strip_prefix('[')?.strip_suffix(']'))
                    .map(String::from);
                let t = Tx {
                    id: id.clone(),
                    account_path: Some(account.path.clone()),
                    is_transfer: other.is_some(),
                    category_path: category.filter(|_| other.is_none()),
                    transfer_account_path: other,
                    date: s("date").unwrap_or_else(|| TODAY.into()),
                    payee: s("payee"),
                    memo: s("memo"),
                    amount: s("amount"),
                    status: s("status").unwrap_or_else(|| "pending".into()),
                    origin: "human".into(),
                    category_source: Some("hand_entry".into()),
                    clearing_status: (fed || marks).then(|| "not_cleared".into()),
                    clearing_date: s("date").or_else(|| Some(TODAY.into())),
                    // Nothing sends a bank row without a feed.
                    waiting_for_bank: Some(fed),
                    unmatched: fed.then(|| "hand_entry".into()),
                    ..Tx::default()
                };
                self.ledger(&account.id).rows.insert(0, t.clone());
                Ok(serde_json::to_value(t).unwrap_or_default())
            }
            ("POST", ["transactions", "transfer"]) => Ok(json!({"id": "transfer"})),
            // No account of an entry marked paid or posted may have a bank feed (purser#1609).
            ("POST", ["transactions", id, "post"])
                if self.find(id).is_some_and(|t| {
                    let fed = |p: &Option<String>| {
                        p.as_deref()
                            .and_then(|p| self.account(p))
                            .is_some_and(|a| has_feed(&a.id))
                    };
                    t.status == "expected" && (fed(&t.account_path) || fed(&t.transfer_account_path))
                }) =>
            {
                Err((
                    422,
                    "one of this entry's accounts has a bank feed; find and link its payment instead"
                        .into(),
                ))
            }
            // The bank rows on either account of a transfer that may be its payment.
            ("GET", ["expected", id, "candidates"]) => {
                let t = self
                    .find(id)
                    .ok_or((404, "Transaction not found".into()))?;
                Ok(json!({"transaction_id": id, "days": 10, "rows": [{
                    "transaction_id": "syn-bank-side", "account_id": "syn-checking",
                    "account_name": "Everyday Checking", "date": t.date,
                    "amount": t.amount.as_deref().unwrap_or("0").trim_start_matches('-'),
                    "payee": "Online transfer", "description": null, "status": "posted"}]}))
            }
            ("POST", ["matching", "match"]) => Ok(json!({"state": "confirmed", "bank_text": {
                "schedule_id": "syn-sched-1", "accepted": false, "offer": "LUCERNE UTIL ONLINE PMT"}})),
            // The schedule takes the bank text a match offered.
            ("PATCH", ["schedules", id]) if body.get("add_payee_match_text").is_some() => {
                if let Some(words) = &self.refuse_bank_text {
                    return Err((422, words.clone()));
                }
                let text = body["add_payee_match_text"].as_str().unwrap_or_default();
                self.bank_texts.push((id.to_string(), text.to_string()));
                Ok(json!({}))
            }
            ("POST", ["transactions", id, verb]) => {
                let t = self
                    .find_mut(id)
                    .ok_or((404, "Transaction not found".into()))?;
                match *verb {
                    "void" => {
                        let amount = t.amount.take();
                        t.amount = Some("0".into());
                        t.void = Some(super::wire::VoidOut {
                            note: body.get("note").and_then(Value::as_str).map(String::from),
                            amount,
                        });
                    }
                    "restore" => {
                        if let Some(v) = t.void.take() {
                            t.amount = v.amount;
                        }
                    }
                    "post" => {
                        t.status = "posted".into();
                        t.waiting_for_bank = None;
                    }
                    "accept-adjustment" => {
                        t.needs_review = false;
                        t.review_reason = None;
                    }
                    _ => {}
                }
                Ok(serde_json::to_value(&*t).unwrap_or_default())
            }
            ("POST", ["expected", id, verb]) => {
                let t = self
                    .find_mut(id)
                    .ok_or((404, "Transaction not found".into()))?;
                if *verb == "enter" {
                    t.status = "pending".into();
                    return Ok(json!({"status": "pending"}));
                }
                t.status = "void".into();
                Ok(json!({"status": "void"}))
            }
            ("PUT", ["transactions", id, "memo"]) => {
                let t = self
                    .find_mut(id)
                    .ok_or((404, "Transaction not found".into()))?;
                t.memo = body
                    .get("memo")
                    .and_then(Value::as_str)
                    .filter(|m| !m.is_empty())
                    .map(String::from);
                Ok(serde_json::to_value(&*t).unwrap_or_default())
            }
            ("PUT", ["transactions", id, "split"]) => {
                let lines = body
                    .get("lines")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                let t = self
                    .find_mut(id)
                    .ok_or((404, "Transaction not found".into()))?;
                t.split_lines = lines.len() as u32;
                t.split_brief = lines
                    .iter()
                    .map(|l| super::wire::SplitBrief {
                        target: l
                            .get("category")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .into(),
                        amount: l
                            .get("amount")
                            .and_then(Value::as_str)
                            .unwrap_or("0")
                            .into(),
                        unbacked: false,
                    })
                    .collect();
                Ok(serde_json::to_value(&*t).unwrap_or_default())
            }
            _ => Err((404, "Not Found".into())),
        }
    }

    fn detail(&mut self, id: &str) -> Result<Value, (u16, String)> {
        let a = self.account(id).ok_or((404, "Account not found".into()))?;
        let checking = has_feed(&a.id);
        let mut v = json!({
            "id": a.id, "name": a.name, "path": a.path, "type": a.account_type,
            "currency": a.currency, "balance": a.balance, "closed_at": a.closed_at,
            "hidden_at": a.hidden_at, "is_virtual": false,
            "favorite_at": self.favorites.contains(id).then_some("2026-12-13T08:00:00Z"),
            "connection_id": checking.then_some("syn-conn"),
            "feed_provider": checking.then_some("simplefin"),
            "min_balance": checking.then_some("500.00"),
            "today_balance": a.balance,
            "last_reconciled_on": self.last_reconciled.get(id),
        });
        let by_hand = self.by_hand(id);
        let mut waiting = || {
            let l = self.ledger(id);
            let waiting: Vec<&Tx> = l.rows.iter().filter(|t| in_not_cleared(t)).collect();
            let total =
                crate::model::sum_decimal(waiting.iter().filter_map(|t| t.amount.as_deref()))
                    .unwrap_or_else(|| "0".into());
            (waiting.len() as i64, total)
        };
        if !checking {
            // Only a card with a credit limit has one without a bank feed.
            v["today_balance"] = Value::Null;
            v["bank_snapshot"] = json!({"status": "not_connected", "comparison": null,
                "comparison_unavailable": "not_connected", "register_balance": null});
        }
        if checking {
            let (count, total) = waiting();
            v["bank_snapshot"] = json!({
                "status": "ok", "balance": "4250.55", "balance_date": "2026-12-12", "freshness": "fresh",
                "available_balance": "4200.55",
                "comparison": {"purser_balance": "4210.5500", "cleared_balance": "4250.55",
                    "pending_at_bank_count": 0, "pending_at_bank_total": "0",
                    "uncleared_count": count, "uncleared_total": total,
                    "not_cleared_count": count, "not_cleared_total": total,
                    "difference": "-40.00", "unexplained_difference": "0"}
            });
        } else if by_hand {
            let (count, total) = waiting();
            v["bank_snapshot"]["register_balance"] = json!({"ledger_cutoff": "today",
                "purser_balance": a.balance, "cleared_balance": "0",
                "pending_at_bank_count": 0, "pending_at_bank_total": "0",
                "uncleared_count": count, "uncleared_total": total,
                "not_cleared_count": count, "not_cleared_total": total});
        }
        Ok(v)
    }

    /// Row `id` loses its clearing mark (its date moved ahead, say).
    #[cfg(test)]
    pub(crate) fn without_mark(&mut self, id: &str) {
        self.find_mut(id).expect("the row").clearing_status = None;
    }

    fn find(&self, id: &str) -> Option<&Tx> {
        self.ledgers
            .values()
            .find_map(|l| l.rows.iter().find(|t| t.id == id))
    }

    fn find_mut(&mut self, id: &str) -> Option<&mut Tx> {
        self.ledgers
            .values_mut()
            .find_map(|l| l.rows.iter_mut().find(|t| t.id == id))
    }
}

struct Filter<'a> {
    statuses: Vec<&'a str>,
    q: String,
    start: String,
    end: String,
    review: bool,
    voided: bool,
}

/// The first account's rows that carry a recommendation or a schedule (an account of 30 rows
/// or more), by their place in the account's rows (the schedule's occurrence and the waiting
/// manual transaction first): a recommended split, a match proposed, a bank row that paid an
/// occurrence. Tests find them by what they carry.
pub const RECOMMENDED_SPLIT_ROW: usize = 22;
pub const MATCHED_ROW: usize = 24;
pub const PAID_ROW: usize = 26;
pub const TRANSFER_CARD_ROW: usize = 28;

fn power_schedule() -> super::wire::ScheduleBrief {
    super::wire::ScheduleBrief {
        id: "syn-schedule-power".into(),
        name: "Lucerne Utilities".into(),
        cadence: "monthly".into(),
    }
}

fn in_not_cleared(t: &Tx) -> bool {
    let cleared = t.clearing_status.as_deref();
    cleared != Some("cleared")
        && (t.unmatched.is_some()
            || (cleared == Some("not_cleared") && (t.status == "posted" || t.origin == "human")))
}

/// Only the first account has a bank feed.
fn has_feed(id: &str) -> bool {
    id == "syn-checking"
}

impl Ledger {
    /// The rows of an account without a bank feed: what a file posted has no mark, what was
    /// entered by hand is not cleared (`marks`: the account keeps marks).
    fn without_a_feed(&mut self, marks: bool) {
        for t in &mut self.rows {
            let by_hand = t.status == "pending";
            if by_hand {
                t.origin = "human".into();
            }
            if !(by_hand && marks) {
                t.clearing_status = None;
                t.clearing_date = None;
            }
        }
    }

    /// Account `k`'s rows (`k` its place in the synthetic accounts; the first is 0).
    fn new(n: usize, k: usize, path: &str) -> Self {
        let first = k == 0;
        let mut rows: Vec<Tx> = (0..n)
            .map(|i| {
                let r = data::synthetic_row(i, n);
                let not_cleared = r.cleared != data::Cleared::Cleared;
                // Every account's rows have ids of their own (a read across accounts lists
                // them together); `data::synthetic_by_id` still reads them.
                let id = if first {
                    r.id
                } else {
                    r.id.replacen("-4000-", &format!("-4{k:03x}-"), 1)
                };
                Tx {
                    id,
                    category_path: Some(category_of(&r.payee).into()),
                    category_source: Some(if i % 7 == 0 { "rule" } else { "deterministic" }.into()),
                    payee: Some(r.payee),
                    amount: Some(r.amount.decimal()),
                    status: if not_cleared { "pending" } else { "posted" }.into(),
                    origin: "import".into(),
                    clearing_status: Some(
                        if not_cleared {
                            "not_cleared"
                        } else {
                            "cleared"
                        }
                        .into(),
                    ),
                    // The first posted row has a reversible personal mark.
                    clearing_marked: first && i == 10,
                    clearing_date: Some(r.date.clone()),
                    date: r.date,
                    account_path: Some(path.into()),
                    ..Tx::default()
                }
            })
            .collect();
        if first && n >= 12 {
            // A bank row with no category: Needs review.
            rows[11].category_path = None;
            rows[11].category_source = None;
            rows[11].needs_review = true;
            rows[11].review_reason = Some("uncategorized".into());
        }
        if first && n >= 30 {
            // A recommended split (purser#1486): the row's amount less a dollar to its own
            // category, and a dollar of dining.
            // (Indices before the two rows inserted at the top below.)
            let r = &mut rows[RECOMMENDED_SPLIT_ROW - 2];
            let units =
                crate::bills::form::to_units(r.amount.as_deref().unwrap_or("0")).unwrap_or(0);
            let dollar: i128 = if units < 0 { -10_000 } else { 10_000 };
            r.split_card_id = Some("syn-split-card".into());
            r.split_card = Some(super::wire::SplitCardOut {
                id: "syn-split-card".into(),
                lines: vec![
                    super::wire::TargetLine {
                        target: r.category_path.clone().unwrap_or_default(),
                        amount: crate::bills::form::from_units(units - dollar),
                    },
                    super::wire::TargetLine {
                        target: "expenses.food.dining".into(),
                        amount: crate::bills::form::from_units(dollar),
                    },
                ],
                copied_from_date: Some("2026-11-13".into()),
                copied_from_amount: r.amount.clone(),
                payee: r.payee.clone(),
                schedule: None,
            });
            // A bank row that paid one of a schedule's occurrences (purser#1485), and one a
            // match is proposed for (`/matching/proposed`).
            rows[PAID_ROW - 2].schedule = Some(power_schedule());
            // A bank row with its open transfer card (purser#1491).
            let r = &rows[TRANSFER_CARD_ROW - 2];
            let card = super::wire::TransferCandidate {
                outgoing_id: r.id.clone(),
                incoming_id: "syn-savings-card".into(),
                amount: r
                    .amount
                    .clone()
                    .unwrap_or_default()
                    .trim_start_matches('-')
                    .into(),
                date_gap_days: 0,
                outgoing_description: r.payee.clone(),
                incoming_description: Some("Online transfer from checking".into()),
                outgoing_account_name: Some("Everyday Checking".into()),
                incoming_account_name: Some("Rainy Day Savings".into()),
                outgoing_date: Some(r.date.clone()),
                incoming_date: Some(r.date.clone()),
                suggestion_id: Some("syn-transfer-card".into()),
            };
            rows[TRANSFER_CARD_ROW - 2].transfer_card = Some(card);
        }
        // Running balances, oldest to newest, from the account's balance today.
        let mut units: i128 = crate::bills::form::to_units("4210.55").unwrap_or(0);
        for t in rows.iter_mut() {
            t.balance = Some(crate::bills::form::from_units(units));
            units -= crate::bills::form::to_units(t.amount.as_deref().unwrap_or("0")).unwrap_or(0);
        }
        if first {
            rows.insert(
                0,
                Tx {
                    id: "5e5e0000-0000-4000-8000-0000000000a1".into(),
                    date: TODAY.into(),
                    payee: Some("Fourth Coffee".into()),
                    amount: Some("-6.25".into()),
                    status: "expected".into(),
                    origin: "human".into(),
                    category_path: Some("expenses.food.dining".into()),
                    category_source: Some("hand_entry".into()),
                    clearing_status: Some("not_cleared".into()),
                    clearing_date: Some(TODAY.into()),
                    waiting_for_bank: Some(true),
                    unmatched: Some("hand_entry".into()),
                    account_path: Some(path.into()),
                    ..Tx::default()
                },
            );
            rows.insert(
                0,
                Tx {
                    id: "5e5e0000-0000-4000-8000-0000000000a2".into(),
                    date: "2026-12-20".into(),
                    payee: Some("Lucerne Utilities".into()),
                    amount: Some("-84.00".into()),
                    status: "expected".into(),
                    origin: "schedule".into(),
                    schedule_id: Some("syn-schedule-power".into()),
                    schedule: Some(power_schedule()),
                    category_path: Some("expenses.utilities".into()),
                    account_path: Some(path.into()),
                    ..Tx::default()
                },
            );
        }
        let matched = (first && n >= 30).then(|| rows[MATCHED_ROW].id.clone());
        Ledger { rows, matched }
    }

    fn matches(&self, t: &Tx, f: &Filter) -> bool {
        let upcoming =
            t.status == "expected" && (t.schedule_id.is_some() || t.date.as_str() > TODAY);
        let unmatched = in_not_cleared(t) && !upcoming;
        let in_view = f.statuses.iter().any(|s| match *s {
            "unmatched" => unmatched,
            "upcoming" => upcoming,
            s => t.status == s,
        });
        if !in_view || (t.void.is_some() && !f.voided) {
            return false;
        }
        if f.review && !t.needs_review {
            return false;
        }
        if !f.start.is_empty() && t.date < f.start {
            return false;
        }
        if !f.end.is_empty() && t.date > f.end {
            return false;
        }
        if !f.q.is_empty() {
            let hay = format!(
                "{} {} {}",
                t.payee.as_deref().unwrap_or(""),
                t.description.as_deref().unwrap_or(""),
                t.memo.as_deref().unwrap_or("")
            )
            .to_lowercase();
            if !f.q.split_whitespace().all(|w| hay.contains(w)) {
                return false;
            }
        }
        true
    }

    fn listed(&self, f: &Filter) -> Vec<Tx> {
        self.rows
            .iter()
            .filter(|t| self.matches(t, f))
            .cloned()
            .collect()
    }
}

/// `sort` and `direction` as the server answers them (its "Register order"): ties newest
/// first, a row with no value last either way. `rows` arrive newest first.
fn sort_rows(rows: &mut [Tx], sort: Option<&str>, ascending: bool) {
    use std::cmp::Ordering;
    let name = |path: &str| {
        CATEGORIES
            .iter()
            .find(|(p, _)| *p == path)
            .map_or(path, |(_, n)| *n)
            .to_lowercase()
    };
    let units = |t: &Tx| t.amount.as_deref().and_then(crate::bills::form::to_units);
    let waiting = |t: &Tx| match t.clearing_status.as_deref() {
        Some("not_cleared") => 0,
        Some("pending") => 1,
        _ => 2,
    };
    fn by<K: Ord>(rows: &mut [Tx], ascending: bool, key: impl Fn(&Tx) -> Option<K>) {
        rows.sort_by(|a, b| match (key(a), key(b)) {
            (Some(a), Some(b)) if ascending => a.cmp(&b),
            (Some(a), Some(b)) => b.cmp(&a),
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            (None, None) => Ordering::Equal,
        });
    }
    match sort {
        Some("payee") => by(rows, ascending, |t| {
            t.payee.as_ref().map(|p| p.to_lowercase())
        }),
        Some("category") => by(rows, ascending, |t| {
            let one = t.split_lines == 0 && !t.is_transfer;
            t.category_path.as_deref().filter(|_| one).map(name)
        }),
        Some("amount") => by(rows, ascending, units),
        Some("cleared") => by(rows, ascending, |t| Some(waiting(t))),
        _ if ascending => rows.reverse(),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(s: &mut Synthetic, path: &str) -> TxPage {
        serde_json::from_value(s.handle("GET", path, None).unwrap()).unwrap()
    }

    #[test]
    fn sorts_as_the_server_does() {
        let mut s = Synthetic::new(300);
        let mut read = |more: &str| {
            page(
                &mut s,
                &format!(
                    "/transactions?account=syn-checking&status=pending&status=posted&status=unmatched&limit=200{more}"
                ),
            )
        };
        let usual = read("");
        assert!(usual.sorts);
        let mut old = read("&sort=date&direction=asc&offset=101").items;
        old.reverse();
        assert_eq!(old[..], usual.items[..], "the exact reverse");
        let payee = |t: &Tx| t.payee.clone().unwrap_or_default().to_lowercase();
        let up = read("&sort=payee&direction=asc");
        assert_eq!(up.total, usual.total);
        assert!(up.items.is_sorted_by_key(payee));
        let place = |t: &Tx| usual.items.iter().position(|u| u.id == t.id);
        assert!(
            up.items.is_sorted_by(|a, b| payee(a) != payee(b)
                || place(b).is_none_or(|b| place(a).is_some_and(|a| a < b))),
            "ties stay newest first"
        );
        let units = |t: &Tx| crate::bills::form::to_units(t.amount.as_deref().unwrap());
        assert!(
            read("&sort=amount&direction=desc")
                .items
                .is_sorted_by(|a, b| units(a) >= units(b))
        );
        assert_eq!(
            read("&sort=cleared&direction=asc").items[0]
                .clearing_status
                .as_deref(),
            Some("not_cleared")
        );
    }

    #[test]
    fn answers_the_registers_reads() {
        let mut s = Synthetic::new(1000);
        let all = page(
            &mut s,
            "/transactions?account=syn-checking&status=pending&status=posted&status=unmatched&limit=200&offset=200",
        );
        assert_eq!(
            all.total, 1001,
            "the rows and the manual entry waiting for the bank"
        );
        assert_eq!(all.items.len(), 200);
        let nc = page(
            &mut s,
            "/transactions?account=syn-checking&status=unmatched&limit=50",
        );
        assert_eq!(nc.items[0].payee.as_deref(), Some("Fourth Coffee"));
        let up = page(
            &mut s,
            "/transactions?account=syn-checking&status=upcoming&limit=50",
        );
        assert_eq!(up.total, 1);
        let review = page(
            &mut s,
            "/transactions?account=syn-checking&status=pending&status=posted&needs_review=true&limit=1",
        );
        assert_eq!(review.total, 1);
        let detail = s.handle("GET", "/accounts/syn-checking", None).unwrap();
        assert_eq!(
            detail["bank_snapshot"]["comparison"]["not_cleared_count"],
            1
        );
    }

    #[test]
    fn writes_change_the_rows() {
        let mut s = Synthetic::new(50);
        let id = data::synthetic_id(3, 50);
        s.handle(
            "PATCH",
            &format!("/transactions/{id}"),
            Some(&json!({"category": "expenses.shopping", "account": "assets.checking"})),
        )
        .unwrap_err(); // not read yet: the ledger is made on first read
        page(
            &mut s,
            "/transactions?account=syn-checking&status=posted&limit=5",
        );
        let t = s
            .handle(
                "PATCH",
                &format!("/transactions/{id}"),
                Some(&json!({"category": "expenses.shopping"})),
            )
            .unwrap();
        assert_eq!(t["category_path"], "expenses.shopping");
        s.handle(
            "POST",
            &format!("/transactions/{id}/void"),
            Some(&json!({"note": "x"})),
        )
        .unwrap();
        let p = page(
            &mut s,
            "/transactions?account=syn-checking&status=posted&limit=200",
        );
        assert!(p.items.iter().all(|t| t.id != id), "voided rows are hidden");
        let added = s
            .handle(
                "POST",
                "/transactions",
                Some(&json!({"account": "assets.checking", "category": "expenses.food.dining",
                    "amount": "-3.00", "date": TODAY, "status": "pending", "payee": "Contoso Coffee"})),
            )
            .unwrap();
        let nc = page(
            &mut s,
            "/transactions?account=syn-checking&status=unmatched&limit=50",
        );
        assert_eq!(nc.items[0].id, added["id"].as_str().unwrap());
    }
}
