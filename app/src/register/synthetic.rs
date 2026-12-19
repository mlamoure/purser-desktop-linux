//! An in-memory stand-in for the server's register routes, for running without a server
//! (`PURSER_SYNTHETIC`) and for the in-process walkthroughs. It answers the same requests
//! (method, path, JSON body) as the server, so the page has one code path.
//!
//! The rows are the spike's synthetic register (`data::synthetic_row`: the first account has
//! `rows` of them, every other account 200), with their categories and running balances, and a
//! few rows the views need: a manual entry waiting for the bank (Not cleared), a scheduled
//! occurrence (Upcoming), a row with no category (Needs review). Writes change the rows held
//! here; everything is synthetic.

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
        self.ledgers
            .entry(account_id.to_string())
            .or_insert_with(|| Ledger::new(n, k, &path))
    }

    /// A read across every account (the search, issue #37): every ledger's matching rows,
    /// newest first as the server lists them (date, then id, descending).
    fn across(&mut self, f: &Filter, offset: usize, limit: usize) -> TxPage {
        let ids: Vec<String> = synthetic_api_accounts().into_iter().map(|a| a.id).collect();
        let mut rows: Vec<Tx> = Vec::new();
        for id in ids {
            let ledger = self.ledger(&id);
            rows.extend(ledger.rows.iter().filter(|t| ledger.matches(t, f)).cloned());
        }
        rows.sort_by(|a, b| b.date.cmp(&a.date).then_with(|| b.id.cmp(&a.id)));
        let total = rows.len();
        let did_you_mean = (total == 0 && f.q == "cofee").then(|| "coffee".to_string());
        TxPage {
            items: rows.into_iter().skip(offset).take(limit).collect(),
            total,
            limit,
            offset,
            did_you_mean,
        }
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
                            "connection_id": (a.id == "syn-checking").then_some("syn-conn")})
                    })
                    .collect(),
            )),
            ("GET", ["accounts", id]) => self.detail(id),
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
            ("GET", ["transactions"]) => {
                let account = get("account").map(String::from);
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
                let page = match account {
                    Some(account) => self.ledger(&account).page(&filter, offset, limit),
                    None => self.across(&filter, offset, limit),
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
            ("GET", ["transactions", id]) => self
                .find(id)
                .map(|t| serde_json::to_value(t).unwrap_or_default())
                .ok_or((404, "Transaction not found".into())),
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
                let id = format!("{:08x}-add0-4000-8000-{:012x}", 0, self.next);
                let s = |k: &str| body.get(k).and_then(Value::as_str).map(String::from);
                if body.get("description").is_some() {
                    return Err((422, "description: a manual write takes memo".into()));
                }
                let t = Tx {
                    id: id.clone(),
                    date: s("date").unwrap_or_else(|| TODAY.into()),
                    payee: s("payee"),
                    memo: s("memo"),
                    amount: s("amount"),
                    status: s("status").unwrap_or_else(|| "pending".into()),
                    origin: "human".into(),
                    category_path: s("category"),
                    category_source: Some("hand_entry".into()),
                    clearing_status: Some("not_cleared".into()),
                    clearing_date: s("date"),
                    waiting_for_bank: Some(true),
                    unmatched: Some("hand_entry".into()),
                    ..Tx::default()
                };
                self.ledger(&account.id).rows.insert(0, t.clone());
                Ok(serde_json::to_value(t).unwrap_or_default())
            }
            ("POST", ["transactions", "transfer"]) => Ok(json!({"id": "transfer"})),
            ("POST", ["transactions", id, verb]) => {
                let t = self
                    .find_mut(id)
                    .ok_or((404, "Transaction not found".into()))?;
                match *verb {
                    "void" => {
                        let amount = t.amount.take();
                        t.amount = Some("0".into());
                        t.void = Some(super::wire::VoidOut {
                            reason: body.get("reason").and_then(Value::as_str).map(String::from),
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
        let checking = a.id == "syn-checking";
        let mut v = json!({
            "id": a.id, "name": a.name, "path": a.path, "type": a.account_type,
            "currency": a.currency, "balance": a.balance, "closed_at": a.closed_at,
            "hidden_at": a.hidden_at, "is_virtual": false,
            "connection_id": checking.then_some("syn-conn"),
            "feed_provider": checking.then_some("simplefin"),
            "min_balance": checking.then_some("500.00"),
            "today_balance": a.balance,
        });
        if checking {
            let (count, total) = {
                let l = self.ledger(id);
                let waiting: Vec<&Tx> = l.rows.iter().filter(|t| t.unmatched.is_some()).collect();
                let total =
                    crate::model::sum_decimal(waiting.iter().filter_map(|t| t.amount.as_deref()))
                        .unwrap_or_else(|| "0".into());
                (waiting.len() as i64, total)
            };
            v["bank_snapshot"] = json!({
                "balance": "4250.55", "balance_date": "2026-12-12", "freshness": "fresh",
                "available_balance": "4200.55",
                "comparison": {"purser_balance": "4210.5500", "cleared_balance": "4250.55",
                    "pending_at_bank_count": 0, "pending_at_bank_total": "0",
                    "uncleared_count": count, "uncleared_total": total,
                    "not_cleared_count": count, "not_cleared_total": total,
                    "difference": "-40.00", "unexplained_difference": "0"}
            });
        }
        Ok(v)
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

impl Ledger {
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
        let unmatched = t.unmatched.is_some() && !upcoming;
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

    fn page(&self, f: &Filter, offset: usize, limit: usize) -> TxPage {
        let mut total = 0;
        let mut items = Vec::new();
        for t in &self.rows {
            if self.matches(t, f) {
                if total >= offset && items.len() < limit {
                    items.push(t.clone());
                }
                total += 1;
            }
        }
        let did_you_mean = (total == 0 && f.q == "cofee").then(|| "coffee".to_string());
        TxPage {
            items,
            total,
            limit,
            offset,
            did_you_mean,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(s: &mut Synthetic, path: &str) -> TxPage {
        serde_json::from_value(s.handle("GET", path, None).unwrap()).unwrap()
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
            Some(&json!({"reason": "other", "note": "x"})),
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
