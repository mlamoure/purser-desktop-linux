//! Synthetic answers to the Overview's reads (no server: `PURSER_SYNTHETIC=1`, the in-process
//! walkthroughs). Synthetic names only; the ledger day is the synthetic chart reads' (Dec 13,
//! 2026). Money is decimal strings.

use serde_json::{Value, json};

/// The answer to `path` (with its query), as the server's would be shaped.
pub fn answer(path: &str) -> Option<Value> {
    let (route, query) = path.split_once('?').unwrap_or((path, ""));
    Some(match route {
        "/connections" => json!([{
            "id": "syn-connection", "provider": "simplefin", "status": "active",
            "last_fetch_at": "2026-12-13T14:05:00Z", "next_fetch_at": null,
        }]),
        "/networth/potential" => json!({
            "as_of": "2026-12-13", "complete": false, "unvested_awards": 2,
            "owned_net_worth": "52360.5500", "owned_assets": "68420.5500",
            "liabilities": "-16060.00", "potential_net_worth": "64360.5500",
            "potential_assets": "80420.5500", "unvested_value": "12000.00",
            "known_unvested_value": "9000.00", "unknown_quantity_awards": 0,
            "unpriced_symbols": ["INIT"], "unsupported_currency_awards": 0,
            "stale_price_symbols": ["ACME"], "oldest_price_as_of": "2026-12-01",
            "next_vest_date": "2027-02-15",
        }),
        "/budgets" => json!([
            {"id": "syn-budget", "name": "Household", "is_active": true},
            {"id": "syn-budget-old", "name": "Last year", "is_active": false},
        ]),
        "/budgets/syn-budget/status" => json!({
            "totals": {
                "expense": {"budget": "2400.00", "actual": "1617.42", "variance": "782.58",
                            "scheduled_remaining": null, "left": "782.58",
                            "days_remaining": 18, "per_day": "43.48"},
                "income": {"budget": "5200.00", "actual": "3100.00", "variance": "-2100.00"},
                "net": {},
            }
        }),
        "/schedules" => json!([
            {"id": "syn-sched-rent", "amount_type": "fixed"},
            {"id": "syn-sched-power", "amount_type": "estimated"},
            {"id": "syn-sched-pay", "amount_type": "fixed"},
        ]),
        "/accounts" => accounts(query.contains("include_hidden=true")),
        "/categories" => json!([
            {"id": "syn-cat-1", "name": "Groceries", "path": "expenses.food.groceries"},
            {"id": "syn-cat-2", "name": "Dining out", "path": "expenses.food.dining"},
            {"id": "syn-cat-3", "name": "Utilities", "path": "expenses.home.utilities"},
            {"id": "syn-cat-4", "name": "Rent", "path": "expenses.home.rent"},
            {"id": "syn-cat-5", "name": "Salary", "path": "income.salary"},
        ]),
        "/transactions" if query.contains("status=expected") => expected(),
        r if r.starts_with("/schedules/") => schedule(r.trim_start_matches("/schedules/"))?,
        "/transactions" => recent(),
        _ => return None,
    })
}

fn accounts(all: bool) -> Value {
    Value::Array(
        crate::model::synthetic_api_accounts()
            .into_iter()
            .filter(|a| all || (a.hidden_at.is_none() && a.closed_at.is_none()))
            .map(|a| {
                json!({"id": a.id, "name": a.name, "path": a.path, "type": a.account_type,
                       "currency": a.currency, "balance": a.balance})
            })
            .collect(),
    )
}

fn txn(id: &str, date: &str, payee: &str, amount: &str, account: &str, extra: Value) -> Value {
    let mut t = json!({
        "id": id, "date": date, "payee": payee, "description": null, "amount": amount,
        "account_path": account, "category_path": null, "status": "posted",
        "is_transfer": false, "transfer_account_path": null, "split_account_path": null,
        "split_lines": 0, "split_brief": [], "needs_review": false, "schedule_id": null,
    });
    if let (Some(t), Value::Object(e)) = (t.as_object_mut(), extra) {
        t.extend(e);
    }
    t
}

/// The next 30 days' expected rows, newest first as the list read sends them.
fn expected() -> Value {
    let items = vec![
        txn(
            "syn-exp-4",
            "2027-01-01",
            "Contoso Property Management",
            "-1450.00",
            "assets.checking",
            json!({"status": "expected", "schedule_id": "syn-sched-rent",
                   "category_path": "expenses.home.rent"}),
        ),
        txn(
            "syn-exp-3",
            "2026-12-31",
            "Woodgrove Payroll",
            "3100.00",
            "assets.checking",
            json!({"status": "expected", "schedule_id": "syn-sched-pay",
                   "category_path": "income.salary"}),
        ),
        txn(
            "syn-exp-2",
            "2026-12-20",
            "Transfer assets.checking -> assets.savings",
            "250.00",
            "assets.checking",
            json!({"status": "expected", "is_transfer": true,
                   "transfer_account_path": "assets.savings"}),
        ),
        txn(
            "syn-exp-1",
            "2026-12-16",
            "Fabrikam Power",
            "-95.00",
            "assets.checking",
            json!({"status": "expected", "schedule_id": "syn-sched-power",
                   "category_path": "expenses.home.utilities"}),
        ),
    ];
    json!({"items": items, "total": 4, "limit": 8, "offset": 0})
}

/// A schedule's occurrences: the expected rows it made. Fabrikam Power's was moved a day later
/// than its slot (an override), so its occurrence date is not the row's date.
fn schedule(id: &str) -> Option<Value> {
    let rows = expected();
    let instances: Vec<Value> = rows["items"]
        .as_array()?
        .iter()
        .filter(|t| t["schedule_id"] == id)
        .map(|t| {
            let date = t["date"].as_str().unwrap_or_default();
            let slot = if t["id"] == "syn-exp-1" {
                "2026-12-15"
            } else {
                date
            };
            json!({"transaction_id": t["id"], "date": date, "occurrence_date": slot,
                   "amount": t["amount"], "status": "expected"})
        })
        .collect();
    (!instances.is_empty())
        .then(|| json!({"id": id, "instances": instances, "matched_instances": []}))
}

/// The newest pending and posted rows, newest first.
fn recent() -> Value {
    let items = vec![
        txn(
            "syn-rec-1",
            "2026-12-13",
            "Northwind Grocers",
            "-96.42",
            "assets.checking",
            json!({"status": "pending", "category_path": "expenses.food.groceries"}),
        ),
        txn(
            "syn-rec-2",
            "2026-12-12",
            "Tailspin Market",
            "-120.00",
            "liabilities.northwind_card",
            json!({"split_lines": 2, "split_brief": [
                {"target": "expenses.food.groceries", "amount": "-80.00", "unbacked": false},
                {"target": "expenses.home.utilities", "amount": "-40.00", "unbacked": false},
            ]}),
        ),
        txn(
            "syn-rec-3",
            "2026-12-11",
            "Contoso Coffee",
            "-4.75",
            "assets.checking",
            json!({"needs_review": true}),
        ),
        txn(
            "syn-rec-4",
            "2026-12-10",
            "Transfer assets.checking -> assets.savings",
            "200.00",
            "assets.checking",
            json!({"is_transfer": true, "transfer_account_path": "assets.savings",
                   "description": "Monthly saving"}),
        ),
        txn(
            "syn-rec-5",
            "2026-12-01",
            "Woodgrove Payroll",
            "3100.00",
            "assets.checking",
            json!({"category_path": "income.salary"}),
        ),
    ];
    json!({"items": items, "total": 5, "limit": 8, "offset": 0})
}
