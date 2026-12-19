//! A stand-in for the server's schedule routes, on synthetic data, for running without a server
//! (`PURSER_SYNTHETIC=1`) and for the in-process walkthroughs. It answers the same requests the
//! page sends to Purser, so the page has one code path. It is not Purser: occurrences are simple
//! steps from the start date, enough to exercise every control. All names are made up.

use super::api::{Account, Instance, Schedule};
use super::cadence::{param, rrule_params};
use super::dates;
use serde_json::{Value, json};

/// The synthetic data's today (the desktop suite's seed date), so screenshots and tests are
/// stable.
pub const TODAY: &str = "2026-12-13";

pub struct Synthetic {
    accounts: Vec<Account>,
    categories: Vec<Account>,
    schedules: Vec<(Schedule, Vec<Instance>)>,
    next_id: u64,
    pub suggestions: i64,
}

/// A refused request: the status and the server's `detail`.
pub type Refused = (u16, String);

fn account(id: &str, name: &str, path: &str, t: &str, close_day: Option<i64>) -> Account {
    Account {
        id: id.into(),
        name: name.into(),
        path: path.into(),
        account_type: t.into(),
        is_virtual: false,
        closed_at: None,
        statement_close_day: close_day,
        currency: "USD".into(),
    }
}

fn category(path: &str, name: &str) -> Account {
    account(path, name, path, "category", None)
}

impl Default for Synthetic {
    fn default() -> Self {
        Self::new()
    }
}

impl Synthetic {
    pub fn new() -> Self {
        let mut s = Synthetic {
            accounts: vec![
                account(
                    "syn-checking",
                    "Everyday Checking",
                    "assets.everyday_checking",
                    "checking",
                    None,
                ),
                account(
                    "syn-savings",
                    "Rainy Day Savings",
                    "assets.rainy_day_savings",
                    "savings",
                    None,
                ),
                account(
                    "syn-card",
                    "Northwind Rewards Card",
                    "liabilities.northwind_rewards_card",
                    "credit_card",
                    Some(20),
                ),
                account(
                    "syn-brokerage",
                    "Contoso Brokerage",
                    "assets.contoso_brokerage",
                    "brokerage",
                    None,
                ),
            ],
            categories: vec![
                category("expenses", "Expenses"),
                category("expenses.housing", "Housing"),
                category("expenses.housing.rent", "Rent"),
                category("expenses.utilities", "Utilities"),
                category("expenses.utilities.power", "Power"),
                category("expenses.utilities.water", "Water"),
                category("expenses.subscriptions", "Subscriptions"),
                category("expenses.health", "Health"),
                category("income", "Income"),
                category("income.salary", "Salary"),
            ],
            schedules: Vec::new(),
            next_id: 1,
            suggestions: 2,
        };
        let seed = [
            json!({"account": "assets.everyday_checking", "payee": "Example Property Co", "category": "expenses.housing.rent",
                   "amount": "-1650.00", "rrule": "FREQ=MONTHLY;BYMONTHDAY=1", "dtstart": "2026-01-01"}),
            json!({"account": "assets.everyday_checking", "payee": "Example Corp Payroll", "category": "income.salary",
                   "amount": "3250.00", "rrule": "FREQ=WEEKLY;INTERVAL=2;BYDAY=FR", "dtstart": "2026-12-04", "date_type": "estimated"}),
            json!({"account": "assets.everyday_checking", "payee": "Lucerne Utilities", "category": "expenses.utilities.power",
                   "amount": "-112.40", "amount_type": "estimated", "estimate_basis": "rolling_avg_3", "amount_match": "any",
                   "rrule": "FREQ=MONTHLY;BYMONTHDAY=18", "dtstart": "2026-01-18"}),
            json!({"account": "assets.everyday_checking", "counterparty_account": "liabilities.northwind_rewards_card",
                   "amount": "-845.12", "amount_type": "estimated", "estimate_basis": "counterparty_balance", "amount_match": "any",
                   "rrule": "FREQ=MONTHLY;BYMONTHDAY=25", "dtstart": "2026-01-25"}),
            json!({"account": "assets.everyday_checking", "payee": "Example Streaming", "category": "expenses.subscriptions",
                   "amount": "-15.99", "rrule": "FREQ=MONTHLY;BYMONTHDAY=9", "dtstart": "2026-01-09", "memo": "family plan"}),
        ];
        for b in seed {
            s.create(&b).expect("seed schedules are valid");
        }
        // One paused schedule, for the Show status choice.
        let id = s.schedules[4].0.id.clone();
        s.set_status(&id, "paused").expect("seeded");
        s
    }

    fn id(&mut self, prefix: char) -> String {
        let n = self.next_id;
        self.next_id += 1;
        format!("0000000{prefix}-0000-4000-8000-{n:012}")
    }

    fn account_by_path(&self, path: &str) -> Option<&Account> {
        self.accounts.iter().find(|a| a.path == path)
    }

    /// Answer one request as Purser would (only the routes this page uses).
    pub fn handle(
        &mut self,
        method: &str,
        path: &str,
        body: Option<&Value>,
    ) -> Result<Value, Refused> {
        let (path, query) = path.split_once('?').unwrap_or((path, ""));
        let q: Vec<(String, String)> = url::form_urlencoded::parse(query.as_bytes())
            .into_owned()
            .collect();
        let qv = |k: &str| -> Vec<String> {
            q.iter()
                .filter(|(a, _)| a == k)
                .map(|(_, v)| v.clone())
                .collect()
        };
        let seg: Vec<&str> = path.trim_matches('/').split('/').collect();
        let empty = json!({});
        let body = body.unwrap_or(&empty);
        match (method, seg.as_slice()) {
            ("GET", ["accounts"]) => Ok(serde_json::to_value(&self.accounts).unwrap_or_default()),
            ("GET", ["categories"]) => {
                Ok(serde_json::to_value(&self.categories).unwrap_or_default())
            }
            ("GET", ["suggestions", "counts"]) => Ok(json!({"total": self.suggestions})),
            ("POST", ["schedules", "detect"]) => {
                let refreshed = self.schedules.len();
                Ok(json!({"created": 0, "refreshed": refreshed, "suggestions": []}))
            }
            ("GET", ["schedules", "payee-match-preview"]) => Ok(self.preview(
                qv("mode")
                    .first()
                    .map(String::as_str)
                    .unwrap_or("automatic"),
                qv("text").first().map(String::as_str).unwrap_or(""),
            )),
            ("GET", ["schedules"]) => {
                let wanted = qv("status");
                let list: Vec<&Schedule> = self
                    .schedules
                    .iter()
                    .map(|(s, _)| s)
                    .filter(|s| wanted.is_empty() || wanted.contains(&s.status))
                    .collect();
                Ok(serde_json::to_value(list).unwrap_or_default())
            }
            ("POST", ["schedules"]) => self.create(body),
            ("POST", ["schedules", "statement-balance"]) => {
                let tx = body["transaction_id"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string();
                let i = self.instance_mut(&tx)?;
                i.statement_balance = body["statement_balance"].as_str().map(String::from);
                i.statement_date = body["statement_date"].as_str().map(String::from);
                i.minimum_due = body["minimum_due"].as_str().map(String::from);
                i.amount = i.statement_balance.as_deref().map(super::rows::negate);
                i.basis = "statement".into();
                Ok(json!({"transaction_id": tx}))
            }
            ("PATCH", ["schedules", "instances", tx, "certainty"]) => {
                let tx = tx.to_string();
                let i = self.instance_mut(&tx)?;
                let c = i.certainty.get_or_insert_with(estimated_certainty);
                for (k, d) in [("amount", &mut c.amount), ("date", &mut c.date)] {
                    if let Some(e) = body.get(k).filter(|e| !e.is_null()) {
                        d.state = e["state"].as_str().unwrap_or_default().into();
                        d.source = e["source"].as_str().unwrap_or_default().into();
                        d.as_of = e["as_of"].as_str().map(String::from);
                        d.note = e["note"].as_str().map(String::from);
                    }
                }
                c.amount_estimated = c.amount.state != "confirmed";
                c.date_estimated = c.date.state != "confirmed";
                c.status = if c.amount_estimated || c.date_estimated {
                    "estimated".into()
                } else {
                    "confirmed".into()
                };
                Ok(serde_json::to_value(&*c).unwrap_or_default())
            }
            ("GET", ["schedules", id]) => {
                let (s, inst) = self.find(id)?;
                let mut v = serde_json::to_value(s).unwrap_or_default();
                v["instances"] = serde_json::to_value(inst).unwrap_or_default();
                v["matched_instances"] = json!([]);
                Ok(v)
            }
            ("PATCH", ["schedules", id]) => self.update(id, body),
            ("POST", ["schedules", id, verb]) => {
                let status = match *verb {
                    "pause" => "paused",
                    "resume" => "active",
                    "end" => "ended",
                    _ => return Err((404, "Not Found".into())),
                };
                self.set_status(id, status)
            }
            ("POST", ["expected", tx, "skip"]) => {
                let tx = tx.to_string();
                for (_, inst) in &mut self.schedules {
                    inst.retain(|i| i.transaction_id != tx);
                }
                self.refresh_next_due();
                Ok(json!({"status": "skipped", "transaction_id": tx}))
            }
            ("POST", ["expected", tx, "enter"]) => {
                let tx = tx.to_string();
                self.instance_mut(&tx)?.status = "pending".into();
                Ok(json!({"status": "pending", "transaction_id": tx}))
            }
            ("POST", ["transactions", tx, "reset-instance"]) => {
                let tx = tx.to_string();
                let amount = self
                    .schedules
                    .iter()
                    .find(|(_, inst)| inst.iter().any(|i| i.transaction_id == tx))
                    .and_then(|(s, _)| s.amount.clone());
                let i = self.instance_mut(&tx)?;
                i.pinned = false;
                i.amount = amount;
                if let Some(o) = i.occurrence_date.clone() {
                    i.date = o;
                }
                Ok(json!({"id": tx}))
            }
            ("PATCH", ["transactions", tx]) => {
                let tx = tx.to_string();
                let i = self.instance_mut(&tx)?;
                if let Some(a) = body["amount"].as_str() {
                    i.amount = Some(a.into());
                }
                if let Some(d) = body["date"].as_str() {
                    i.date = d.into();
                }
                i.pinned = true;
                Ok(json!({"id": tx}))
            }
            ("GET", ["transactions"]) => Ok(json!({"items": [
                {"id": "00000000-0000-4000-9000-000000000001", "date": "2026-11-18", "amount": "-104.80", "split_lines": 2}
            ], "total": 1})),
            ("GET", ["transactions", _id]) => Ok(
                json!({"split": {"account_path": "assets.everyday_checking", "lines": [
                    {"target": "expenses.utilities.power", "amount": "-74.80", "kind": "category"},
                    {"target": "expenses.utilities.water", "amount": "-30.00", "kind": "category", "memo": "meter"}
                ]}}),
            ),
            _ => Err((404, "Not Found".into())),
        }
    }

    fn find(&self, id: &str) -> Result<&(Schedule, Vec<Instance>), Refused> {
        self.schedules
            .iter()
            .find(|(s, _)| s.id == id)
            .ok_or((404, "Schedule not found".into()))
    }

    fn instance_mut(&mut self, tx: &str) -> Result<&mut Instance, Refused> {
        self.schedules
            .iter_mut()
            .flat_map(|(_, inst)| inst.iter_mut())
            .find(|i| i.transaction_id == tx)
            .ok_or((404, "Transaction not found".into()))
    }

    fn set_status(&mut self, id: &str, status: &str) -> Result<Value, Refused> {
        let (s, inst) = self
            .schedules
            .iter_mut()
            .find(|(s, _)| s.id == id)
            .ok_or((404, "Schedule not found".into()))?;
        if s.status == "ended" {
            return Err((409, "This schedule has ended.".into()));
        }
        s.status = status.into();
        if status == "ended" {
            s.ended_at = Some(format!("{TODAY}T12:00:00Z"));
            inst.retain(|i| i.status != "expected");
            s.next_due = None;
        }
        Ok(serde_json::to_value(&*s).unwrap_or_default())
    }

    fn preview(&self, mode: &str, text: &str) -> Value {
        let rows = [
            ("LUCERNE UTIL ONLINE PMT", "2026-11-18", 1),
            ("EXAMPLE STREAMING", "2026-11-09", 12),
            ("NORTHWIND GROCERS 0042", "2026-12-12", 40),
        ];
        let rule = mode != "automatic" && !text.trim().is_empty();
        let t = text.trim().to_ascii_uppercase();
        let mut matched = 0;
        let out: Vec<Value> = rows
            .iter()
            .map(|(p, d, n)| {
                let m = rule.then(|| {
                    if mode == "equals" {
                        *p == t
                    } else {
                        p.split_whitespace()
                            .any(|w| t.split_whitespace().any(|x| x == w))
                    }
                });
                if m == Some(true) {
                    matched += 1;
                }
                json!({"payee": p, "description": null, "last_date": d, "count": n, "matches": m})
            })
            .collect();
        json!({"rows": out, "matched": matched, "scanned": rows.len()})
    }

    fn create(&mut self, b: &Value) -> Result<Value, Refused> {
        let account = b["account"].as_str().unwrap_or_default();
        let account = self
            .account_by_path(account)
            .ok_or((422, "Unknown account".into()))?
            .clone();
        let id = self.id('5');
        let mut s: Schedule = serde_json::from_value(json!({
            "id": id, "account_id": account.id, "name": "", "dtstart": TODAY,
            "rrule": "FREQ=MONTHLY", "status": "active", "source": "user",
            "autopost_policy": "auto_post", "amount_type": "fixed", "amount_match": "exact",
        }))
        .map_err(|e| (500, e.to_string()))?;
        self.apply(&mut s, b)?;
        let inst = self.instances(&s);
        self.schedules.push((s, inst));
        self.refresh_next_due();
        Ok(serde_json::to_value(&self.schedules.last().expect("pushed").0).unwrap_or_default())
    }

    fn update(&mut self, id: &str, b: &Value) -> Result<Value, Refused> {
        let ix = self
            .schedules
            .iter()
            .position(|(s, _)| s.id == id)
            .ok_or((404, "Schedule not found".into()))?;
        let mut s = self.schedules[ix].0.clone();
        if s.status == "ended" {
            return Err((409, "This schedule has ended.".into()));
        }
        self.apply(&mut s, b)?;
        let inst = self.instances(&s);
        self.schedules[ix] = (s.clone(), inst);
        self.refresh_next_due();
        Ok(serde_json::to_value(&self.schedules[ix].0).unwrap_or_default())
    }

    /// Apply the fields a create or update body carries.
    fn apply(&self, s: &mut Schedule, b: &Value) -> Result<(), Refused> {
        let text = |k: &str| b.get(k).map(|v| v.as_str().map(String::from));
        if let Some(v) = text("payee") {
            s.payee = v.filter(|p| !p.is_empty());
        }
        if let Some(v) = text("memo") {
            s.memo = v.filter(|p| !p.is_empty());
        }
        if let Some(v) = text("category") {
            s.category_path = v;
        }
        if let Some(v) = text("counterparty_account") {
            s.counterparty_account_id = match v {
                Some(p) => Some(
                    self.account_by_path(&p)
                        .ok_or((422, "Unknown account".into()))?
                        .id
                        .clone(),
                ),
                None => None,
            };
            if s.counterparty_account_id.is_some() {
                s.payee = None;
            }
        }
        for (k, slot) in [
            ("amount", &mut s.amount),
            ("estimate_basis", &mut s.estimate_basis),
            ("within_amount", &mut s.within_amount),
            ("within_percent", &mut s.within_percent),
            ("payee_match_text", &mut s.payee_match_text),
            ("payment_amount", &mut s.payment_amount),
            ("later_estimate", &mut s.later_estimate),
            ("ends_on", &mut s.ends_on),
        ] {
            if let Some(v) = text(k) {
                *slot = v;
            }
        }
        for (k, slot) in [
            ("amount_type", &mut s.amount_type),
            ("amount_match", &mut s.amount_match),
            ("autopost_policy", &mut s.autopost_policy),
            ("date_type", &mut s.date_type),
            ("dtstart", &mut s.dtstart),
            ("rrule", &mut s.rrule),
        ] {
            if let Some(Some(v)) = text(k) {
                *slot = v;
            }
        }
        if let Some(Some(v)) = text("payee_match") {
            s.payee_match = Some(v);
        }
        if let Some(n) = b.get("match_days").and_then(Value::as_i64) {
            s.match_days = Some(n);
        }
        if let Some(v) = b.get("later_window") {
            s.later_window = v.as_i64();
        }
        if b.get("once").and_then(Value::as_bool) == Some(true) {
            s.once = true;
            s.rrule = super::cadence::ONCE_RRULE.into();
        } else if b.get("rrule").is_some() {
            s.once = false;
        }
        if let Some(lines) = b.get("lines").filter(|l| l.is_array()) {
            s.lines = serde_json::from_value(lines.clone()).map_err(|e| (422, e.to_string()))?;
            s.on_difference = b["on_difference"].as_str().map(String::from);
            s.difference_target = b["difference_target"].as_str().map(String::from);
        }
        if s.payee.is_none() && s.memo.is_none() && s.counterparty_account_id.is_none() {
            return Err((
                422,
                "A schedule needs a payee, a memo or a transfer account.".into(),
            ));
        }
        s.name = s
            .memo
            .clone()
            .or_else(|| s.payee.clone())
            .or_else(|| {
                s.counterparty_account_id.as_ref().and_then(|id| {
                    self.accounts
                        .iter()
                        .find(|a| &a.id == id)
                        .map(|a| a.name.clone())
                })
            })
            .unwrap_or_default();
        Ok(())
    }

    /// Up to three occurrences from today on (one for a one-time schedule).
    fn instances(&mut self, s: &Schedule) -> Vec<Instance> {
        if s.status == "ended" {
            return Vec::new();
        }
        let p = rrule_params(&s.rrule);
        let start = dates::parse(&s.dtstart).unwrap_or_default();
        let today = dates::parse(TODAY).unwrap_or_default();
        let until = s.ends_on.as_deref().and_then(dates::parse);
        let interval: i64 = param(&p, "INTERVAL")
            .and_then(|v| v.parse().ok())
            .unwrap_or(1);
        let mut days = Vec::new();
        if s.once || param(&p, "COUNT") == Some("1") {
            days.push(start);
        } else {
            let mut d = start;
            let mut guard = 0;
            while days.len() < 3 && guard < 2000 {
                guard += 1;
                if d >= today && until.is_none_or(|u| d <= u) {
                    days.push(d);
                }
                d = match param(&p, "FREQ") {
                    Some("WEEKLY") => d + 7 * interval,
                    Some("DAILY") => d + interval,
                    Some("YEARLY") => add_months(d, 12 * interval),
                    _ => add_months(d, interval),
                };
            }
        }
        days.into_iter()
            .map(|d| {
                let day = dates::iso(d);
                Instance {
                    transaction_id: self.id('7'),
                    amount: s.amount.clone(),
                    basis: if s.amount_type == "estimated" {
                        s.estimate_basis.clone().unwrap_or_else(|| "last".into())
                    } else {
                        "fixed".into()
                    },
                    certainty: (s.amount_type == "estimated").then(estimated_certainty),
                    date: day.clone(),
                    minimum_due: None,
                    occurrence_date: Some(day),
                    overdue: false,
                    pinned: false,
                    statement_balance: None,
                    statement_date: None,
                    status: "expected".into(),
                }
            })
            .collect()
    }

    fn refresh_next_due(&mut self) {
        for (s, inst) in &mut self.schedules {
            s.next_due = inst
                .iter()
                .filter(|i| i.status == "expected")
                .map(|i| i.date.clone())
                .min();
        }
    }
}

fn add_months(days: i64, n: i64) -> i64 {
    let (y, m, d) = dates::civil(days);
    let total = y * 12 + i64::from(m) - 1 + n;
    dates::days_from_civil(
        total.div_euclid(12),
        (total.rem_euclid(12) + 1) as u32,
        d.min(28),
    )
}

fn estimated_certainty() -> super::api::Certainty {
    let dim = |source: &str| super::api::Dimension {
        state: "estimated".into(),
        source: source.into(),
        as_of: Some(TODAY.into()),
        note: Some("From the schedule's history.".into()),
        evidence_value: None,
    };
    super::api::Certainty {
        status: "estimated".into(),
        amount_estimated: true,
        date_estimated: false,
        amount: dim("history"),
        date: dim("history"),
        original: None,
        actual: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_routes_answer_as_the_page_expects() {
        let mut s = Synthetic::new();
        let active: Vec<Schedule> =
            serde_json::from_value(s.handle("GET", "/schedules?status=active", None).unwrap())
                .unwrap();
        assert_eq!(active.len(), 4);
        let rent = &active[0];
        assert_eq!(rent.next_due.as_deref(), Some("2027-01-01"));
        s.handle("POST", &format!("/schedules/{}/pause", rent.id), None)
            .unwrap();
        let d: super::super::api::ScheduleDetail = serde_json::from_value(
            s.handle("GET", &format!("/schedules/{}", rent.id), None)
                .unwrap(),
        )
        .unwrap();
        assert_eq!(d.schedule.status, "paused");
        assert_eq!(d.instances.len(), 3);
        let tx = d.instances[0].transaction_id.clone();
        s.handle("POST", &format!("/expected/{tx}/skip"), None)
            .unwrap();
        s.handle("POST", &format!("/schedules/{}/end", rent.id), None)
            .unwrap();
        assert!(
            s.handle(
                "PATCH",
                &format!("/schedules/{}", rent.id),
                Some(&json!({"payee": "x"}))
            )
            .is_err()
        );
        let created = s
            .handle(
                "POST",
                "/schedules",
                Some(&json!({"account": "assets.everyday_checking", "payee": "Example Gym",
                    "amount": "-45.00", "rrule": "FREQ=MONTHLY;BYMONTHDAY=14", "dtstart": "2026-12-14"})),
            )
            .unwrap();
        assert_eq!(created["next_due"], "2026-12-14");
        assert_eq!(created["name"], "Example Gym");
    }
}
