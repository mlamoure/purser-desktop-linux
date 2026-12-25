//! A small in-memory stand-in for the server's attention reads and writes, for the app on
//! synthetic data (`PURSER_SYNTHETIC=1`) and the in-process walkthroughs: one item of every
//! Needs attention type, answering the same paths as the server, with writes that change what
//! the next read says. Synthetic names and amounts only; money as decimal strings.
//!
//! It is not the server: it keeps no rules beyond what the page needs to see a decision land
//! (an item goes, a count drops, Undo brings a card back).

use serde_json::{Value, json};
use std::collections::BTreeSet;

pub struct Fake {
    /// Expected rows (late bills and unmatched entries) still open.
    bills: Vec<Value>,
    /// Suggestion cards: (card, open).
    suggestions: Vec<(Value, bool)>,
    /// Review rows per account: (account id, name, uncategorized, recent, adjustments).
    review: Vec<(String, String, u32, u32, u32)>,
    other: u32,
    other_hidden: bool,
    logins: bool,
    closed_rule: bool,
    merges: bool,
    confirmed: Vec<Value>,
    attached: Vec<Value>,
    /// Every write, as `METHOD path`, for the tests.
    pub calls: Vec<(String, String, Option<Value>)>,
    reviewed: BTreeSet<String>,
}

const TODAY: &str = "2026-12-13";

impl Default for Fake {
    fn default() -> Self {
        Fake::new()
    }
}

fn s(kind: &str, id: &str, headline: &str, draft: Value, summary: Value) -> (Value, bool) {
    (
        json!({
            "id": id, "kind": kind, "headline": headline, "source": "detector",
            "confidence": "0.82", "seen_count": 3, "draft": draft, "evidence_summary": summary,
            "status": "open", "created_at": "2026-12-01T09:00:00Z",
        }),
        true,
    )
}

impl Fake {
    pub fn new() -> Fake {
        let bill = |id: &str, payee: &str, amount: &str, date: &str, aging: i64, extra: Value| {
            let mut b = json!({
                "transaction_id": id, "account_id": "syn-checking",
                "account_name": "Everyday Checking", "aging_days": aging, "amount": amount,
                "date": date, "description": null, "payee": payee, "flow": "payment",
                "connected": true, "attention": "late_bill", "has_proposed_match": false,
                "schedule_id": "syn-sched-1", "one_time": false,
            });
            if let (Value::Object(b), Value::Object(e)) = (&mut b, extra) {
                b.extend(e);
            }
            b
        };
        Fake {
            bills: vec![
                bill(
                    "syn-bill-electric",
                    "Lucerne Utilities",
                    "-84.2500",
                    "2026-12-01",
                    12,
                    json!({}),
                ),
                bill(
                    "syn-bill-tax",
                    "Property tax installment",
                    "-1250.00",
                    "2026-12-05",
                    8,
                    json!({"connected": false, "schedule_id": null, "one_time": true,
                           "account_id": "syn-savings", "account_name": "Rainy Day Savings"}),
                ),
                bill(
                    "syn-entry-1",
                    "Fourth Coffee",
                    "-18.40",
                    "2026-12-03",
                    10,
                    json!({"attention": "unmatched_entry", "hand_entry": true, "schedule_id": null}),
                ),
            ],
            suggestions: vec![
                s(
                    "match",
                    "syn-match-1",
                    "Streaming plan",
                    json!({"expected_id": "syn-exp-1", "posted_id": "syn-post-1",
                           "account": "assets.checking", "label": "Streaming plan",
                           "expected_date": "2026-12-08", "expected_amount": "-15.99",
                           "posted_date": "2026-12-09", "posted_amount": "-16.49",
                           "variance": "-0.50", "posted_description": "FABRIKAM STREAMING",
                           "schedule_id": "syn-sched-2"}),
                    json!({}),
                ),
                s(
                    "match",
                    "syn-match-2",
                    "Gym membership",
                    json!({"expected_id": "syn-exp-2", "posted_id": "syn-post-2",
                           "account": "assets.checking", "label": "Gym membership",
                           "expected_date": "2026-12-10", "expected_amount": "-45.00",
                           "posted_date": "2026-12-10", "posted_amount": "-45.00",
                           "variance": "0", "posted_description": "ALPINE SKI HOUSE GYM"}),
                    json!({}),
                ),
                s(
                    "match",
                    "syn-match-3",
                    "Car insurance",
                    json!({"expected_id": "syn-exp-3", "posted_id": "syn-post-3",
                           "account": "assets.checking", "label": "Car insurance",
                           "expected_date": "2026-12-01", "expected_amount": "-1060.00",
                           "posted_date": "2026-11-30", "posted_amount": "-472.87",
                           "variance": "587.13", "posted_description": "TAILSPIN INSURANCE",
                           "reason": "price_changed"}),
                    json!({}),
                ),
                s(
                    "transfer_pair",
                    "syn-pair-1",
                    "Everyday Checking → Rainy Day Savings, $500.00",
                    json!({"outgoing_id": "syn-out-1", "incoming_id": "syn-in-1",
                           "from_account": "assets.checking", "to_account": "assets.savings",
                           "amount": "500.00", "outgoing_date": "2026-12-04",
                           "incoming_date": "2026-12-05", "date_gap_days": 1,
                           "outgoing_description": "ONLINE TRANSFER", "incoming_description": "DEPOSIT"}),
                    json!({}),
                ),
                s(
                    "schedule",
                    "syn-sched-sugg-1",
                    "Litware Books, monthly, $12.99",
                    json!({"account": "liabilities.northwind_card", "payee": "Litware Books",
                           "rrule": "FREQ=MONTHLY;BYMONTHDAY=3", "dtstart": "2027-01-03",
                           "amount": "-12.99", "amount_type": "fixed"}),
                    json!({"count": 6, "first": "2026-07-03", "last": "2026-12-03",
                           "amount_range": {"low": "-12.99", "high": "-12.99"}, "cadence": "monthly"}),
                ),
                s(
                    "trade_rule",
                    "syn-trade-1",
                    "Mark Contoso Brokerage buys as securities trades",
                    json!({"account": "assets.contoso_brokerage", "account_id": "syn-brokerage",
                           "match_field": "description", "match_mode": "prefix",
                           "match_text": "BUY ", "direction": "debit"}),
                    json!({"count": 2, "projected_matches": 4}),
                ),
                s(
                    "sign_change",
                    "syn-sign-1",
                    "The bank re-sent 2 transactions with the opposite sign",
                    json!({"account": "liabilities.northwind_card", "account_id": "syn-card",
                           "feed_invert": false, "count": 2, "skipped": 2, "imported": 0,
                           "pairs": [{"date": "2026-12-02", "was": "-42.10", "now": "42.10", "original_id": "syn-t-1", "outcome": "skipped"},
                                     {"date": "2026-12-03", "was": "-9.75", "now": "9.75", "original_id": "syn-t-2", "outcome": "skipped"}]}),
                    json!({}),
                ),
            ],
            review: vec![
                ("syn-checking".into(), "Everyday Checking".into(), 12, 5, 0),
                ("syn-savings".into(), "Rainy Day Savings".into(), 0, 0, 1),
            ],
            other: 40,
            other_hidden: false,
            logins: true,
            closed_rule: true,
            merges: true,
            confirmed: vec![json!({
                "match_id": "syn-auto-1", "account_id": "syn-checking",
                "account_name": "Everyday Checking", "decided_at": "2026-12-12T08:00:00Z",
                "expected_amount": "-64.00", "expected_date": "2026-12-11", "label": "Phone plan",
                "posted_amount": "-64.00", "posted_date": "2026-12-11", "rule": "exact",
                "schedule_id": "syn-sched-3", "variance": "0",
            })],
            attached: Vec::new(),
            calls: Vec::new(),
            reviewed: BTreeSet::new(),
        }
    }

    fn open_kind(&self, kind: &str) -> Vec<&Value> {
        self.suggestions
            .iter()
            .filter(|(v, open)| *open && v["kind"] == kind)
            .map(|(v, _)| v)
            .collect()
    }

    fn summary(&self) -> Value {
        let late = self
            .bills
            .iter()
            .filter(|b| b["attention"] == "late_bill")
            .count() as u32;
        let entries = self.bills.len() as u32 - late;
        let k = |kind: &str| self.open_kind(kind).len() as u32;
        let unc: u32 = self.review.iter().map(|r| r.2).sum();
        let recent: u32 = self.review.iter().map(|r| r.3).sum();
        let adj: u32 = self.review.iter().map(|r| r.4).sum();
        let ty = |key: &str,
                  title: &str,
                  level: &str,
                  help: &str,
                  count: u32,
                  counted: u32,
                  kinds: Value| {
            json!({"key": key, "title": title, "level": level, "help": help, "count": count,
                   "counted": counted, "kinds": kinds, "legacy_keys": []})
        };
        let kinds = |names: &[&str]| {
            Value::Array(
                names
                    .iter()
                    .map(|n| json!({"kind": n, "count": k(n)}))
                    .collect(),
            )
        };
        let types = vec![
            ty(
                "late_bills",
                "Late bills",
                "problem",
                "Planned payments and deposits past their date with nothing recorded yet. Find the payment or say what happened.",
                late,
                late,
                json!([]),
            ),
            ty(
                "unmatched_entries",
                "Unmatched entries",
                "problem",
                "Entries you recorded that no bank transaction has matched. Find the transaction or correct the entry.",
                entries,
                entries,
                json!([]),
            ),
            ty(
                "reconciliation_adjustments",
                "Reconciliation adjustments",
                "problem",
                "A reconcile posted a difference nobody has explained or accepted.",
                adj,
                adj,
                json!([]),
            ),
            ty(
                "sign_changes",
                "Bank sign changes",
                "problem",
                "A bank re-sent transactions with the opposite sign: new ones on that account may be landing backwards.",
                k("sign_change"),
                k("sign_change"),
                kinds(&["sign_change"]),
            ),
            ty(
                "bank_connections",
                "Bank connections",
                "problem",
                "A bank login needs you: sign in again at SimpleFIN Bridge.",
                u32::from(self.logins),
                u32::from(self.logins),
                json!([]),
            ),
            ty(
                "rules_to_closed_accounts",
                "Rules to closed accounts",
                "problem",
                "An active rule sends rows to an account that is closed, so it files nothing. Reopen the account or change the rule.",
                u32::from(self.closed_rule),
                u32::from(self.closed_rule),
                json!([]),
            ),
            ty(
                "payment_variations",
                "Confirm matches",
                "decide",
                "Review scheduled transactions and their proposed bank matches.",
                k("match"),
                k("match"),
                kinds(&["match"]),
            ),
            ty(
                "possible_transfers",
                "Possible transfers",
                "decide",
                "Bank transactions that may be one movement between your accounts, or the bank row of a split's account line.",
                k("transfer_pair") + k("split_backing"),
                k("transfer_pair") + k("split_backing"),
                kinds(&["transfer_pair", "split_backing"]),
            ),
            ty(
                "split_entries",
                "Split entries to merge",
                "decide",
                "A bank row that equals several split lines counted before it came. Review and merge the row with the lines it covers.",
                u32::from(self.merges),
                u32::from(self.merges),
                json!([]),
            ),
            ty(
                "uncategorized",
                "Uncategorized transactions",
                "decide",
                "Bank transactions with no category. Only recent ones count toward the total; every one stays listed.",
                unc,
                recent,
                json!([]),
            ),
            ty(
                "recommended_schedules",
                "Recommended scheduled transactions",
                "recommended",
                "Repeating payments Purser found, to add to your forecast.",
                k("schedule"),
                0,
                kinds(&["schedule"]),
            ),
            ty(
                "category_rules",
                "Category rules",
                "recommended",
                "Ways to file incoming transactions like ones you filed before. A new rule stays a draft until you activate it.",
                k("split") + k("trade_rule"),
                0,
                kinds(&["split", "transfer_link", "trade_rule"]),
            ),
            ty(
                "uncategorized_other",
                "Other uncategorized transactions",
                "recommended",
                "Transactions with no category that need no review, such as imported history. Categorize them for complete reports.",
                if self.other_hidden {
                    0
                } else {
                    u32::from(self.other > 0)
                },
                0,
                json!([]),
            ),
            ty(
                "confirmed_automatically",
                "Confirmed automatically",
                "done",
                "Matched by a schedule's rule, or to a split entry, in the last 7 days. Nothing to decide.",
                (self.confirmed.len() + self.attached.len()) as u32,
                0,
                json!([]),
            ),
        ];
        let counted: u32 = types
            .iter()
            .map(|t| t["counted"].as_u64().unwrap_or(0) as u32)
            .sum();
        let level = |key: &str, title: &str| {
            let ts: Vec<&Value> = types.iter().filter(|t| t["level"] == key).collect();
            json!({"key": key, "title": title, "help": "",
                   "count": ts.iter().map(|t| t["count"].as_u64().unwrap_or(0)).sum::<u64>(),
                   "counted": ts.iter().map(|t| t["counted"].as_u64().unwrap_or(0)).sum::<u64>()})
        };
        json!({
            "counted": counted, "uncategorized_days": 30,
            "levels": [level("problem", "Problems"), level("decide", "To decide"),
                       level("recommended", "Recommendations"), level("done", "Done for you")],
            "types": types,
        })
    }

    /// The Needs attention count the sidebar shows.
    pub fn counted(&self) -> u32 {
        self.summary()["counted"].as_u64().unwrap_or(0) as u32
    }

    /// A read: `(status, body)`.
    pub fn get(
        &mut self,
        path: &str,
        query: &[(String, String)],
        body: Option<&Value>,
    ) -> (u16, Value) {
        let q = |k: &str| query.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str());
        let ok = |v: Value| (200, v);
        if let Some(asked) = path.strip_prefix("/payees?") {
            return ok(crate::payees::synthetic(asked));
        }
        match path {
            "/attention/summary" => ok(self.summary()),
            "/accounts" => {
                let shown: Vec<String> = crate::model::synthetic_accounts()
                    .into_iter()
                    .map(|a| a.id)
                    .collect();
                ok(json!(
                    crate::model::synthetic_api_accounts()
                        .iter()
                        .filter(|a| shown.contains(&a.id))
                        .map(|a| json!({"id": a.id, "name": a.name, "path": a.path}))
                        .collect::<Vec<_>>()
                ))
            }
            "/matching/proposed" => ok(json!([
                {"id": "syn-proposal-1", "expected_id": "syn-exp-1", "posted_id": "syn-post-1",
                 "schedule_name": "Streaming plan", "expected_category": "expenses.subscriptions",
                 "expected_lines": []},
            ])),
            "/categories" => ok(json!([
                {"path": "expenses.dining", "name": "Dining"},
                {"path": "expenses.dining.coffee", "name": "Coffee"},
                {"path": "expenses.books", "name": "Books"},
                {"path": "expenses.subscriptions", "name": "Subscriptions"},
            ])),
            "/matching/unmatched" => ok(Value::Array(self.bills.clone())),
            "/transactions/review-summary" => ok(json!({
                "accounts": self.review.iter().map(|(id, name, u, _, a)| json!({
                    "account_id": id, "name": name, "path": name, "uncategorized": u,
                    "reconciliation_adjustments": a, "total": u + a, "pending": 0, "agent_pending": 0,
                })).collect::<Vec<_>>(),
                "uncategorized_other": {"count": self.other, "oldest_date": "2019-03-02",
                                        "newest_date": "2026-10-28", "q": "uncategorized"},
            })),
            "/matching/auto-confirmed" => ok(Value::Array(self.confirmed.clone())),
            "/suggestions/attached-automatically" => ok(Value::Array(self.attached.clone())),
            "/connections/inventory" => ok(if self.logins {
                json!([{"connection_id": "syn-conn", "last_sync_at": null, "stale_days": 0,
                        "status": "ok", "logins": [{"conn_id": "syn-login", "institution": "Contoso Bank",
                        "action": "repair", "issue": {"message": "The bank asks you to sign in again."},
                        "accounts": []}]}])
            } else {
                json!([])
            }),
            "/rules" => ok(if self.closed_rule {
                json!([{"id": "syn-rule-1", "action": "-> [Old Travel Fund]", "predicate": "payee = Margie's Travel",
                        "state": "active", "target_closed": true, "type": "categorize", "priority": 1,
                        "applied_count": 3, "note": null, "window_days": null}])
            } else {
                json!([])
            }),
            "/merges" => ok(if self.merges {
                json!([{"account": "Rainy Day Savings", "account_id": "syn-savings",
                        "account_name": "Rainy Day Savings",
                        "entries": [
                            {"transaction_id": "syn-split-1", "line": 1, "amount": "200.00", "date": "2026-12-01", "payee": "Paycheck split", "waiting_days": 12, "no_counterpart": false},
                            {"transaction_id": "syn-split-2", "line": 1, "amount": "300.00", "date": "2026-12-02", "payee": "Bonus split", "waiting_days": 11, "no_counterpart": false}],
                        "rows": [{"transaction_id": "syn-row-1", "amount": "500.00", "date": "2026-12-03", "description": "DEPOSIT", "status": "posted"}],
                        "combinations": [{"row": {"transaction_id": "syn-row-1", "amount": "500.00", "date": "2026-12-03", "description": "DEPOSIT", "status": "posted"},
                                          "entries": [
                                            {"transaction_id": "syn-split-1", "line": 1, "amount": "200.00", "date": "2026-12-01", "payee": "Paycheck split", "days_from_row": -2},
                                            {"transaction_id": "syn-split-2", "line": 1, "amount": "300.00", "date": "2026-12-02", "payee": "Bonus split", "days_from_row": -1}],
                                          "total": "500.00", "difference": "0.00", "same_payee": false}],
                        "undone": []}])
            } else {
                json!([])
            }),
            "/suggestions" => {
                let kind = q("kind").unwrap_or_default();
                let limit: usize = q("limit").and_then(|l| l.parse().ok()).unwrap_or(10);
                ok(Value::Array(
                    self.open_kind(kind)
                        .into_iter()
                        .take(limit)
                        .cloned()
                        .collect(),
                ))
            }
            "/matching/link-preview" => {
                let counts =
                    body.and_then(|b| b.get("counts")).and_then(Value::as_bool) == Some(true);
                ok(
                    json!({"automatic": true, "covered_by": null, "earlier": if counts { json!(2) } else { Value::Null },
                          "later": 0, "reason": {"linked_before": 1, "would_link": 0}, "repeats": true,
                          "rule": {"sentence": "Link a transfer of $500.00 from Everyday Checking to Rainy Day Savings", "fields": {}},
                          "start": null}),
                )
            }
            "/transactions" => ok(json!({"items": [
                {"id": "syn-post-9", "date": "2026-12-09", "amount": "-15.99", "payee": "FABRIKAM STREAMING", "status": "posted"},
                {"id": "syn-post-8", "date": "2026-12-07", "amount": "-22.00", "payee": "CONTOSO COFFEE", "status": "posted"},
            ], "total": 2})),
            p if p.starts_with("/expected/") && p.ends_with("/candidates") => {
                let days: i64 = q("days").and_then(|d| d.parse().ok()).unwrap_or(10);
                ok(
                    json!({"transaction_id": "", "automatic_days": 10, "days": days,
                          "wider_days": if days < 30 { json!(30) } else { Value::Null }, "truncated": false,
                          "rows": [{"transaction_id": "syn-cand-1", "account_id": "syn-checking",
                                    "account_name": "Everyday Checking", "amount": "-84.25",
                                    "amount_difference": "0.00", "date": "2026-12-02", "days_apart": 1,
                                    "description": "LUCERNE UTIL", "payee": "Lucerne Utilities",
                                    "in_automatic_window": true, "status": "posted"},
                                   {"transaction_id": "syn-cand-2", "account_id": "syn-checking",
                                    "account_name": "Everyday Checking", "amount": "-81.00",
                                    "amount_difference": "3.25", "date": "2026-11-28", "days_apart": -3,
                                    "description": "LUCERNE", "payee": null,
                                    "in_automatic_window": true, "status": "posted"}]}),
                )
            }
            p if p.starts_with("/expected/") => {
                let id = p.trim_start_matches("/expected/");
                match self.bills.iter().find(|b| b["transaction_id"] == id) {
                    Some(b) => ok(json!({
                        "transaction_id": id, "account_id": b["account_id"], "account_name": b["account_name"],
                        "amount": b["amount"], "attention": b["attention"], "can_match": b["connected"] != false,
                        "connected": b["connected"], "counterparty_name": null, "currency": "USD",
                        "date": b["date"], "description": b["description"], "flow": b["flow"],
                        "hand_entry": b["hand_entry"].as_bool().unwrap_or(false), "late": true, "ledger_today": TODAY,
                        "next_date": if b["one_time"] == true { Value::Null } else { json!("2027-01-01") },
                        "one_time": b["one_time"], "open": true, "payee": b["payee"],
                        "recurring": b["schedule_id"].is_string() && b["one_time"] != true,
                        "remind_on": null, "resolution": null, "schedule_id": b["schedule_id"], "status": "expected",
                    })),
                    None => ok(json!({
                        "transaction_id": id, "account_id": null, "account_name": null, "amount": null,
                        "attention": null, "can_match": false, "connected": true, "counterparty_name": null,
                        "currency": "USD", "date": TODAY, "description": null, "flow": "payment",
                        "hand_entry": false, "late": false, "ledger_today": TODAY, "next_date": null,
                        "one_time": false, "open": false, "payee": null, "recurring": false, "remind_on": null,
                        "resolution": {"kind": "matched", "payee": "a bank transaction", "auto": true},
                        "schedule_id": null, "status": "posted",
                    })),
                }
            }
            p if p.starts_with("/suggestions/") => {
                let id = p.trim_start_matches("/suggestions/");
                match self.suggestions.iter().find(|(v, _)| v["id"] == id) {
                    Some((v, _)) => {
                        let mut v = v.clone();
                        v["evidence"] = json!({"occurrences": [
                            {"date": "2026-11-03", "amount": "-12.99", "transaction_id": null},
                            {"date": "2026-12-03", "amount": "-12.99", "transaction_id": null}],
                            "gaps": {"median_days": 30, "misses": 0, "out_of_bucket": 0}});
                        ok(v)
                    }
                    None => (404, json!({"detail": "suggestion not found"})),
                }
            }
            _ => (404, json!({"detail": "Not Found"})),
        }
    }

    /// A write: `(status, body)`.
    pub fn send(&mut self, method: &str, path: &str, body: Option<&Value>) -> (u16, Value) {
        self.calls
            .push((method.to_string(), path.to_string(), body.cloned()));
        let parts: Vec<&str> = path.trim_start_matches('/').split('/').collect();
        match (method, parts.as_slice()) {
            ("POST", ["expected", id, action]) => {
                let Some(ix) = self.bills.iter().position(|b| b["transaction_id"] == *id) else {
                    return (
                        409,
                        json!({"detail": {"code": "expected_settled", "message": "settled",
                               "resolution": {"kind": "matched", "payee": "a bank transaction", "auto": true}}}),
                    );
                };
                self.bills.remove(ix);
                let remind = (*action == "remind").then(|| "2026-12-14".to_string());
                let mut out = json!({"transaction_id": id, "date": TODAY, "status": "done",
                                     "remind_on": remind});
                if *action == "link" {
                    out["bank_text"] = json!({"schedule_id": "syn-sched-1", "accepted": false,
                                              "offer": "LUCERNE UTIL ONLINE PMT"});
                }
                (200, out)
            }
            ("POST", ["suggestions", id, "decide"]) => {
                let decision = body
                    .and_then(|b| b.get("decision"))
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                let Some(entry) = self.suggestions.iter_mut().find(|(v, _)| v["id"] == *id) else {
                    return (404, json!({"detail": "suggestion not found"}));
                };
                entry.1 = false;
                let card = entry.0.clone();
                let mut out = json!({"suggestion": card});
                if card["kind"] == "match" && decision == "accept" && card["id"] == "syn-match-1" {
                    out["amount_match_offer"] = json!({"confirmed": 3, "schedule_id": "syn-sched-2", "suggested_percent": "5"});
                    out["price_change_offer"] = json!({"schedule_id": "syn-sched-2", "from_amount": "-15.99", "to_amount": "-16.49"});
                }
                // The card asking about the payee: its schedule did not take the bank's text.
                if card["kind"] == "match"
                    && decision == "accept"
                    && card["draft"]["reason"] == "payee"
                {
                    out["match"] = json!({"id": "syn-match-made", "state": "confirmed",
                        "bank_text": {"schedule_id": card["draft"]["schedule_id"], "accepted": false,
                                      "offer": card["draft"]["posted_description"]}});
                }
                if card["kind"] == "trade_rule" && decision == "accept" {
                    out["rule"] = json!({"id": "syn-new-rule"});
                    out["projected_matches"] = json!(4);
                }
                (200, out)
            }
            ("POST", ["suggestions", id, "undo"]) => {
                if let Some(entry) = self.suggestions.iter_mut().find(|(v, _)| v["id"] == *id) {
                    entry.1 = true;
                    return (200, entry.0.clone());
                }
                if let Some(ix) = self.attached.iter().position(|a| a["suggestion_id"] == *id) {
                    self.attached.remove(ix);
                    return (200, json!({}));
                }
                (404, json!({"detail": "suggestion not found"}))
            }
            ("POST", ["matching", id, "review"]) => {
                self.reviewed.insert(id.to_string());
                self.confirmed.retain(|c| c["match_id"] != *id);
                (200, json!({"match_id": id}))
            }
            ("POST", ["matching", "match"]) => (
                200,
                json!({"id": "syn-match-made", "state": "confirmed",
                           "bank_text": {"schedule_id": "syn-sched-2", "accepted": false,
                                         "offer": "EXAMPLE STRM 0042"}}),
            ),
            ("PATCH", ["schedules", _]) => (200, json!({})),
            ("POST", ["rules", _, "state"]) => (200, json!({})),
            ("POST", ["attention", "dismiss"]) => {
                let b = body.cloned().unwrap_or(Value::Null);
                match b["kind"].as_str().unwrap_or_default() {
                    "uncategorized_other" => match b["decision"].as_str().unwrap_or_default() {
                        "restore" => {
                            self.other_hidden = false;
                            (200, json!({"kind": "uncategorized_other", "hidden": false}))
                        }
                        "snooze" => {
                            self.other_hidden = true;
                            (
                                200,
                                json!({"kind": "uncategorized_other", "hidden": true, "until": "2027-01-12"}),
                            )
                        }
                        _ => {
                            self.other_hidden = true;
                            (200, json!({"kind": "uncategorized_other", "hidden": true}))
                        }
                    },
                    kind @ ("recommended_schedules" | "category_rules") => {
                        let kinds: &[&str] = if kind == "category_rules" {
                            &["split", "trade_rule"]
                        } else {
                            &["schedule"]
                        };
                        let open = self
                            .suggestions
                            .iter()
                            .filter(|(v, o)| {
                                *o && kinds.contains(&v["kind"].as_str().unwrap_or_default())
                            })
                            .count() as u64;
                        if b["confirm_count"].as_u64() != Some(open) {
                            return (
                                422,
                                json!({"detail": format!("re-send with confirm_count={open}")}),
                            );
                        }
                        for (v, o) in &mut self.suggestions {
                            if kinds.contains(&v["kind"].as_str().unwrap_or_default()) {
                                *o = false;
                            }
                        }
                        (200, json!({"kind": kind, "dismissed": open}))
                    }
                    _ => (422, json!({"detail": "unknown kind"})),
                }
            }
            ("POST", ["merges"]) => {
                let dry =
                    body.and_then(|b| b.get("dry_run")).and_then(Value::as_bool) == Some(true);
                let entries = body
                    .and_then(|b| b.get("entries"))
                    .cloned()
                    .unwrap_or(json!([]));
                let rows = body
                    .and_then(|b| b.get("row_ids"))
                    .cloned()
                    .unwrap_or(json!([]));
                if !dry {
                    self.merges = false;
                }
                (
                    200,
                    json!({"account": "Rainy Day Savings", "account_id": "syn-savings",
                             "amount": "500.00", "date": "2026-12-03", "dry_run": dry, "kind": "merge",
                             "entries": entries, "rows": rows.as_array().map(|r| r.iter().map(|id| json!({"transaction_id": id})).collect::<Vec<_>>()).unwrap_or_default()}),
                )
            }
            _ => (404, json!({"detail": "Not Found"})),
        }
    }
}
