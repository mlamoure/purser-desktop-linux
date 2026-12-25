//! Posted rows are immutable. Preview a correction before approving its
//! balance changes and match removals. Reuse one retry key per approval.
use super::{forms::EditDraft, rows, wire::Tx};
use serde_json::{Value, json};

pub fn editable(t: &Tx) -> bool {
    t.status == "posted"
        && t.void.is_none()
        && !t.value_change
        && !t.securities_trade
        && !t.starting_balance
        && !t.opening_balance
        && !t.balance_adjustment
}

/// A memo is an annotation on the resulting transaction. It never goes
/// through the correction endpoint.
pub fn edit_body(
    t: &Tx,
    path: &str,
    edit: &EditDraft,
    category: &str,
) -> Result<Option<Value>, String> {
    let before = EditDraft::of(t);
    let mut body = json!({"account":t.split_account_path.as_deref().unwrap_or(path)});
    if edit.date.trim() != before.date {
        if edit.date.trim().is_empty() || !super::views::valid_day(&edit.date) {
            return Err("Enter a date in YYYY-MM-DD format.".into());
        }
        body["date"] = json!(edit.date.trim());
    }
    if edit.payee != before.payee {
        body["payee"] = json!(edit.payee);
    }
    if t.split_lines == 0 {
        if edit.amount.trim() != before.amount {
            if !edit.amount_ok() {
                return Err("Enter a signed amount such as -25.00.".into());
            }
            body["amount"] = json!(edit.amount.trim());
        }
        if category != rows::category_value(t) {
            body["category"] = json!(category);
        }
    }
    Ok((body.as_object().is_some_and(|o| o.len() > 1)).then_some(body))
}

fn array(v: &Value) -> Result<&[Value], String> {
    v.as_array()
        .map(Vec::as_slice)
        .ok_or_else(|| "Incomplete correction preview. Reload the register.".into())
}
fn amount(v: &Value) -> Result<String, String> {
    let (Some(account), Some(amount), Some(currency)) = (
        v["account"].as_str(),
        v["amount"].as_str(),
        v["currency"].as_str(),
    ) else {
        return Err("Missing account, amount or currency in the preview.".into());
    };
    Ok(format!("{account} · {amount} {currency}"))
}

pub struct Review {
    pub body: Value,
    pub lines: Vec<String>,
    pub remove: bool,
}

pub fn review(mut body: Value, preview: &Value) -> Result<Review, String> {
    let Some(token) = preview["preview_token"].as_str().filter(|t| t.len() == 64) else {
        return Err("Missing preview token. Please review the edit again.".into());
    };
    let removals = array(&preview["remove_matches"])?;
    let affected = array(&preview["affected"])?;
    let deltas = array(&preview["deltas"])?;
    let mut lines = vec![];
    if !removals.is_empty() {
        lines.push("Saving this edit removes these matches.".into());
    }
    for removal in removals {
        lines.push(crate::kit::values::humanize(
            removal["kind"].as_str().unwrap_or("match"),
        ));
        for id in array(&removal["transaction_ids"])? {
            let Some(row) = affected.iter().find(|r| &r["transaction_id"] == id) else {
                return Err("Missing affected row. Reload the register.".into());
            };
            lines.push(format!(
                "{} · {}",
                row["date"].as_str().unwrap_or_default(),
                row["description"]
                    .as_str()
                    .or_else(|| row["payee"].as_str())
                    .or_else(|| id.as_str())
                    .unwrap_or_default()
            ));
            for posting in array(&row["postings"])? {
                lines.push(amount(posting)?);
            }
        }
    }
    lines.push(
        if deltas.is_empty() {
            "Balances stay the same."
        } else {
            "Account balance changes"
        }
        .into(),
    );
    for delta in deltas {
        lines.push(amount(delta)?);
    }
    let remove = !removals.is_empty();
    body["preview_token"] = json!(token);
    body["remove_matches"] = json!(remove);
    body["retry_key"] = json!(retry_key());
    Ok(Review {
        body,
        lines,
        remove,
    })
}

fn retry_key() -> String {
    let mut bytes = rand::random::<[u8; 16]>();
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let h = format!("{:032x}", u128::from_be_bytes(bytes));
    format!(
        "{}-{}-{}-{}-{}",
        &h[..8],
        &h[8..12],
        &h[12..16],
        &h[16..20],
        &h[20..]
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn memo_is_never_part_of_a_posted_edit() {
        let t = Tx {
            status: "posted".into(),
            amount: Some("-100.0012".into()),
            ..Default::default()
        };
        let mut draft = EditDraft::of(&t);
        draft.memo = "Personal".into();
        assert!(editable(&t));
        assert_eq!(edit_body(&t, "a", &draft, "").unwrap(), None);
        draft.amount = "-100.0013".into();
        assert_eq!(
            edit_body(&t, "a", &draft, "expenses.food").unwrap(),
            Some(json!({"account":"a","amount":"-100.0013","category":"expenses.food"}))
        );
    }
    #[test]
    fn requires_an_explicit_review_of_match_removals() {
        let preview = json!({"preview_token":"x".repeat(64),"remove_matches":[{"kind":"transfer","transaction_ids":["b"]}],"affected":[{"transaction_id":"b","payee":"Cafe","postings":[{"account":"cash","currency":"USD","amount":"-12.34"}]}],"deltas":[{"account":"bank","amount":"-0.0001","currency":"USD"}]});
        let r = review(json!({"account":"cash"}), &preview).unwrap();
        assert!(r.remove && r.lines.join(" ").contains("-0.0001 USD"));
        assert_eq!(r.body["remove_matches"], true);
        assert_eq!(r.body["retry_key"].as_str().unwrap().len(), 36);
        assert_eq!(r.body["preview_token"], preview["preview_token"]);
        assert!(review(json!({}), &json!({"preview_token":"x".repeat(64)})).is_err());
    }
}
