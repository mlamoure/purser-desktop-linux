//! Reconcile (server #1612) as the stand-in answers it: the not-cleared list and the figures of
//! what is ticked, added in whole units, never in floats.
use super::{Synthetic, TODAY, Tx, has_feed};
use crate::bills::form::{from_units, to_units};
use serde_json::{Value, json};

/// The synthetic bank's cleared figure for the first account, on every day.
const CLEARED: &str = "4250.55";

type Answer = Result<Value, (u16, String)>;

fn not_ahead(as_of: &str) -> Result<(), (u16, String)> {
    if as_of > TODAY {
        return Err((422, format!("{as_of} is in the future")));
    }
    Ok(())
}

fn units(s: &str) -> i128 {
    to_units(s).unwrap_or(0)
}

fn amount(t: &Tx) -> i128 {
    units(t.amount.as_deref().unwrap_or("0"))
}

fn kind(t: &Tx) -> (&'static str, &'static str) {
    if t.is_transfer {
        ("transfer", "Transfer")
    } else if t.status == "pending" && t.origin == "import" {
        ("pending_at_bank", "Pending at the bank")
    } else if t.schedule_id.is_some() {
        ("scheduled", "Scheduled transaction")
    } else if t.origin == "human" {
        ("manual_transaction", "Manual transaction")
    } else {
        ("transaction", "Transaction")
    }
}

fn listed(t: &Tx, as_of: &str) -> bool {
    t.void.is_none()
        && t.date.as_str() <= as_of
        && matches!(
            t.clearing_status.as_deref(),
            Some("not_cleared" | "pending")
        )
}

impl Synthetic {
    /// The account keeps clearing marks: it has the bank feed, or is cleared by hand. On another
    /// nothing is listed and nothing can be ticked.
    fn has_marks(&self, id: &str) -> bool {
        has_feed(id) || self.by_hand(id)
    }

    /// The bank's figure with a feed; without one, the balance less what is not cleared.
    fn cleared_balance(&mut self, id: &str) -> i128 {
        let own = match self.account(id) {
            Some(a) if !has_feed(id) => {
                let balance = units(a.balance.as_deref().unwrap_or("0"));
                let ledger = self.ledger(id);
                let waiting: i128 = ledger
                    .rows
                    .iter()
                    .filter(|t| listed(t, TODAY))
                    .map(amount)
                    .sum();
                balance - waiting
            }
            _ => units(CLEARED),
        };
        own + self.reconciled
    }

    pub(super) fn not_cleared(&mut self, id: &str, as_of: Option<&str>) -> Answer {
        if self.before_reconcile_list {
            return Err((404, "Not Found".into()));
        }
        self.account(id).ok_or((404, "Account not found".into()))?;
        let cleared = self.cleared_balance(id);
        let as_of = as_of.unwrap_or(TODAY).to_string();
        not_ahead(&as_of)?;
        let marks = self.has_marks(id);
        let rows: Vec<Tx> = self
            .ledger(id)
            .rows
            .iter()
            .filter(|t| marks && listed(t, &as_of))
            .cloned()
            .collect();
        let items: Vec<Value> = rows
            .iter()
            .map(|t| {
                let (kind, label) = kind(t);
                json!({"transaction_id": t.id, "date": t.date, "amount": from_units(amount(t)),
                    "kind": kind, "kind_label": label, "payee": t.payee,
                    "transfer_account": t.transfer_account_path, "memo": t.memo,
                    "description": t.description})
            })
            .collect();
        let online = has_feed(id).then(|| {
            json!({"balance": self.online_balance, "statement_balance": self.online_balance,
                "balance_date": TODAY, "includes_pending": self.includes_pending})
        });
        Ok(json!({"account_id": id, "currency": "USD", "as_of": as_of,
            "cleared_balance": from_units(cleared), "online_balance": online, "items": items}))
    }

    pub(super) fn reconcile(&mut self, id: &str, body: &Value) -> Answer {
        self.reconciles.push(body.clone());
        let account = self.account(id).ok_or((404, "Account not found".into()))?;
        let cleared = self.cleared_balance(id);
        let as_of = body["as_of"].as_str().unwrap_or(TODAY).to_string();
        not_ahead(&as_of)?;
        let statement = body["statement_balance"]
            .as_str()
            .and_then(to_units)
            .ok_or((422, "statement_balance: not an amount".to_string()))?;
        // A card's statement prints what is owed as a positive number.
        let target = if account.account_type == "credit_card" {
            -statement
        } else {
            statement
        };
        let ids: std::collections::HashSet<String> = body["included_ids"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|v| v.as_str().map(String::from))
            .collect();
        let dry_run = body["dry_run"] == true;
        let marks = self.has_marks(id);
        let ledger = self.ledger(id);
        // One that can never be marked is refused in the words of the mark itself.
        if let Some(t) = ledger
            .rows
            .iter()
            .find(|t| ids.contains(&t.id) && (!marks || t.clearing_status.is_none()))
        {
            return Err((
                422,
                format!(
                    "transaction {}: the side on {} has no clearing mark to change",
                    t.id, account.path
                ),
            ));
        }
        let there: std::collections::HashSet<&str> = ledger
            .rows
            .iter()
            .filter(|t| listed(t, &as_of))
            .map(|t| t.id.as_str())
            .collect();
        let gone: Vec<&str> = ids
            .iter()
            .map(String::as_str)
            .filter(|id| !there.contains(id))
            .collect();
        if !gone.is_empty() {
            return Err((
                422,
                format!(
                    "{} does not list these as not cleared on or before {as_of}: {}",
                    account.path,
                    gone.join(", ")
                ),
            ));
        }
        let (mut included, mut marked) = (0, 0);
        for t in ledger.rows.iter_mut().filter(|t| ids.contains(&t.id)) {
            included += amount(t);
            if kind(t).0 != "pending_at_bank" {
                marked += 1;
                if !dry_run {
                    t.clearing_status = Some("cleared".into());
                    t.clearing_marked = true;
                }
            }
        }
        let ledger_balance = cleared + included;
        let adjustment = target - ledger_balance;
        if !dry_run {
            self.reconciled += adjustment;
            self.last_reconciled.insert(id.to_string(), as_of.clone());
        }
        Ok(
            json!({"reconciliation_id": (!dry_run).then_some("syn-reconciliation"),
            "account_id": id, "as_of": as_of, "statement_balance": from_units(statement),
            "target_balance": from_units(target), "ledger_balance": from_units(ledger_balance),
            "adjustment": from_units(adjustment), "rows_cleared": marked,
            "cleared_balance": from_units(cleared), "included_total": from_units(included),
            "included_count": ids.len(), "dry_run": dry_run}),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The mark changes clearing only: the manual transaction leaves Not cleared, and still
    /// waits for its bank transaction.
    #[test]
    fn a_marked_manual_transaction_still_waits_for_its_bank_transaction() {
        let id = "5e5e0000-0000-4000-8000-0000000000a1";
        let waiting = "/transactions?account=syn-checking&status=unmatched&limit=50";
        let mut s = Synthetic::new(30);
        let has = |list: &Value, key: &str| {
            let mut rows = list[key].as_array().into_iter().flatten();
            rows.any(|t| t["transaction_id"] == id || t["id"] == id)
        };
        let page = s.handle("GET", waiting, None).unwrap();
        assert!(page["items"].as_array().is_some_and(|i| !i.is_empty()));
        assert!(has(&s.not_cleared("syn-checking", None).unwrap(), "items"));
        let mark = json!({"account": "syn-checking", "cleared": true});
        s.handle("PUT", &format!("/transactions/{id}/cleared"), Some(&mark))
            .unwrap();
        let t = s.find(id).unwrap();
        assert_eq!(t.clearing_status.as_deref(), Some("cleared"));
        assert_eq!(t.unmatched.as_deref(), Some("hand_entry"));
        assert_eq!(t.waiting_for_bank, Some(true));
        assert_eq!(
            crate::register::rows::clearing_action(t),
            Some(crate::register::rows::Action::SetCleared(false))
        );
        let page = s.handle("GET", waiting, None).unwrap();
        assert!(!has(&page, "items"));
        assert!(!has(&s.not_cleared("syn-checking", None).unwrap(), "items"));
    }

    #[test]
    fn a_day_ahead_is_refused_by_the_list_and_the_figures() {
        let mut s = Synthetic::new(30);
        assert_eq!(
            s.not_cleared("syn-checking", Some("2026-12-14"))
                .unwrap_err()
                .0,
            422
        );
        let body = json!({"as_of": "2026-12-14", "statement_balance": "1", "included_ids": []});
        assert_eq!(s.reconcile("syn-checking", &body).unwrap_err().0, 422);
    }
}
