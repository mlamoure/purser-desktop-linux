//! The register's forms without the UI: what each checks, says and sends (the web's
//! `AddTransaction.tsx`, `EditHandEntry`, the override, `VoidForm.tsx`, the accept panel and
//! `SplitEditor.tsx`). Each form ends in one [`Request`]: the method, path and JSON body.
//! Amounts stay decimal strings; sums are exact integer ten-thousandths, never a float.
//!
//! The split editor's lines ([`SplitDraft`]) and the category choice
//! ([`super::category::options`]) are the row editor Needs attention's edit-then-accept forms
//! reuse (issue #26).

use super::rows::{Names, SECURITIES_TRADE};
use super::wire::{AccountDetail, Named, Tx};
use crate::bills::form::{from_units, to_units};
use serde_json::{Map, Value, json};

/// One write.
#[derive(Clone, Debug, PartialEq)]
pub struct Request {
    pub method: &'static str,
    pub path: String,
    pub body: Option<Value>,
}

impl Request {
    pub fn post(path: impl Into<String>, body: Option<Value>) -> Self {
        Request {
            method: "POST",
            path: path.into(),
            body,
        }
    }

    pub fn put(path: impl Into<String>, body: Value) -> Self {
        Request {
            method: "PUT",
            path: path.into(),
            body: Some(body),
        }
    }

    pub fn patch(path: impl Into<String>, body: Value) -> Self {
        Request {
            method: "PATCH",
            path: path.into(),
            body: Some(body),
        }
    }
}

/// A positive decimal with at most four places (NUMERIC(20,4)).
pub fn positive_amount(s: &str) -> bool {
    let s = s.trim();
    let (int, frac) = s.split_once('.').unwrap_or((s, ""));
    !int.is_empty()
        && int.len() <= 16
        && frac.len() <= 4
        && int.bytes().all(|b| b.is_ascii_digit())
        && frac.bytes().all(|b| b.is_ascii_digit())
        && to_units(s).is_some_and(|u| u != 0)
}

/// A signed decimal with at most four places, not zero.
pub fn signed_amount(s: &str) -> bool {
    let t = s.trim();
    let body = t.strip_prefix('-').unwrap_or(t);
    positive_amount(body)
}

// ---- Add transaction ---------------------------------------------------------------------------

/// How an entry is saved: it waits for the bank's row (`expected`), posts now, or, for a
/// transfer with a bank feed on only one side, counts now and the fed side's row joins it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EntryMode {
    Waits,
    Posts,
    OneSide,
}

/// By whether each account's bank sends its own rows (`sends_own_rows`); `there` is a
/// transfer's other account.
pub fn entry_mode(here: bool, there: Option<bool>) -> EntryMode {
    match there {
        None => {
            if here {
                EntryMode::Waits
            } else {
                EntryMode::Posts
            }
        }
        Some(there) => match (here, there) {
            (true, true) => EntryMode::Waits,
            (false, false) => EntryMode::Posts,
            _ => EntryMode::OneSide,
        },
    }
}

/// The Add transaction form.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AddDraft {
    pub date: String,
    pub payee: String,
    /// The person's note (purser#1487): manual writes take `memo`, never `description`.
    pub memo: String,
    /// A category path or `[account path]` (a transfer).
    pub category: String,
    pub amount: String,
    /// Money in.
    pub money_in: bool,
}

pub const DIRECTIONS: [(&str, &str); 2] = [("out", "Money out"), ("in", "Money in")];

impl AddDraft {
    pub fn new(today: &str) -> Self {
        AddDraft {
            date: today.to_string(),
            ..AddDraft::default()
        }
    }

    pub fn transfer_to(&self) -> Option<&str> {
        self.category
            .strip_prefix('[')
            .and_then(|v| v.strip_suffix(']'))
    }

    /// The mode, once a transfer's other account is known (None while it is not).
    pub fn mode(&self, account: &AccountDetail, accounts: &[Named]) -> Option<EntryMode> {
        let here = account.sends_own_rows();
        match self.transfer_to() {
            None => Some(entry_mode(here, None)),
            Some(p) => accounts
                .iter()
                .find(|a| a.path == p)
                .map(|o| entry_mode(here, Some(o.sends_own_rows()))),
        }
    }

    pub fn amount_ok(&self) -> bool {
        positive_amount(&self.amount)
    }

    pub fn can_save(&self, account: &AccountDetail, accounts: &[Named]) -> bool {
        crate::bills::dates::is_day(self.date.trim())
            && super::views::valid_day(&self.date)
            && !self.category.is_empty()
            && self.amount_ok()
            && self.mode(account, accounts).is_some()
    }

    /// The help line under the form.
    pub fn help(&self, account: &AccountDetail, accounts: &[Named]) -> String {
        let transfer = self.transfer_to().is_some();
        let fed_name = if account.sends_own_rows() {
            account.name.clone()
        } else {
            self.transfer_to()
                .and_then(|p| accounts.iter().find(|a| a.path == p))
                .map(|a| a.name.clone())
                .unwrap_or_default()
        };
        let mut s = match self.mode(account, accounts) {
            Some(EntryMode::Waits) if transfer => "Both accounts have a bank feed, so the transfer waits for both bank transactions before it counts.".to_string(),
            Some(EntryMode::Waits) => "The manual transaction counts from its date. When the bank’s transaction matches, it takes the entry’s place.".into(),
            Some(EntryMode::OneSide) => format!("Only {fed_name}'s bank sends a transaction for this transfer, so it counts on both accounts now; {fed_name}'s bank transaction joins it when it arrives."),
            Some(EntryMode::Posts) if transfer => "Neither account's bank sends a transaction for this transfer, so it is posted and counts in both balances now.".into(),
            Some(EntryMode::Posts) => "The manual transaction counts from its date.".into(),
            None => String::new(),
        };
        if !self.amount.trim().is_empty() && !self.amount_ok() {
            s.push_str(" Enter an amount such as 25.00, without a sign.");
        }
        s.trim().to_string()
    }

    /// The write, as the web sends it.
    pub fn request(&self, account: &AccountDetail, accounts: &[Named], today: &str) -> Request {
        let amount = self.amount.trim().to_string();
        let mut text = Map::new();
        if !self.payee.trim().is_empty() {
            text.insert("payee".into(), json!(self.payee.trim()));
        }
        if !self.memo.trim().is_empty() {
            text.insert("memo".into(), json!(self.memo.trim()));
        }
        let date = self.date.trim().to_string();
        if let Some(to) = self.transfer_to() {
            let status = match self.mode(account, accounts).unwrap_or(EntryMode::Posts) {
                EntryMode::Waits => "expected",
                EntryMode::Posts => "posted",
                EntryMode::OneSide => "pending",
            };
            let (from, to) = if self.money_in {
                (to.to_string(), account.path.clone())
            } else {
                (account.path.clone(), to.to_string())
            };
            let mut body = json!({"from_account": from, "to_account": to, "amount": amount,
                "date": date, "status": status});
            body.as_object_mut().expect("object").extend(text);
            return Request::post("/transactions/transfer", Some(body));
        }
        let status = if date.as_str() > today {
            "expected"
        } else {
            "pending"
        };
        let mut body = json!({
            "account": account.path,
            "category": self.category,
            "amount": if self.money_in { amount } else { format!("-{amount}") },
            "date": date,
            "status": status,
        });
        body.as_object_mut().expect("object").extend(text);
        Request::post("/transactions", Some(body))
    }

    /// After saving: whether it waits for the bank, is dated ahead, is a transfer.
    pub fn outcome(
        &self,
        account: &AccountDetail,
        accounts: &[Named],
        today: &str,
    ) -> (bool, bool, bool) {
        (
            self.mode(account, accounts) == Some(EntryMode::Waits),
            self.date.trim() > today,
            self.transfer_to().is_some(),
        )
    }
}

// ---- Edit a manual entry ------------------------------------------------------------------------

/// The text a decimal shows in an edit field: no trailing zeros past cents.
pub fn edit_text(amount: Option<&str>) -> String {
    amount
        .map(crate::bills::form::edit_text)
        .unwrap_or_default()
}

/// Edit a manual transaction (or a manual transfer no bank row backs) before its bank row
/// arrives: date, payee, memo and amount, only what changed.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct EditDraft {
    pub date: String,
    pub payee: String,
    pub memo: String,
    pub amount: String,
}

impl EditDraft {
    pub fn of(t: &Tx) -> Self {
        EditDraft {
            date: t.date.clone(),
            payee: t.payee.clone().unwrap_or_default(),
            memo: t.memo.clone().unwrap_or_default(),
            amount: edit_text(t.amount.as_deref()),
        }
    }

    pub fn amount_ok(&self) -> bool {
        signed_amount(&self.amount)
    }

    /// The PATCH, or None when nothing changed.
    pub fn request(&self, t: &Tx, account_path: &str) -> Option<Request> {
        let mut body = Map::new();
        if !self.date.is_empty() && self.date != t.date {
            body.insert("date".into(), json!(self.date.trim()));
        }
        if self.payee.trim() != t.payee.as_deref().unwrap_or("") {
            body.insert("payee".into(), json!(self.payee.trim()));
        }
        if self.memo.trim() != t.memo.as_deref().unwrap_or("") {
            body.insert("memo".into(), json!(self.memo.trim()));
        }
        let amount = self.amount.trim();
        if t.amount.is_none() || edit_text(t.amount.as_deref()) != amount {
            body.insert("amount".into(), json!(amount));
            body.insert("account".into(), json!(account_path));
        }
        (!body.is_empty())
            .then(|| Request::patch(format!("/transactions/{}", t.id), Value::Object(body)))
    }
}

/// Override one occurrence: its amount and date, only what changed (an amount names the
/// register's account, the side a transfer instance's amount is).
pub fn override_request(t: &Tx, amount: &str, date: &str, account_path: &str) -> Option<Request> {
    let mut body = Map::new();
    let amount = amount.trim();
    let same_amount = match (to_units(amount), t.amount.as_deref().and_then(to_units)) {
        (Some(a), Some(b)) => a == b,
        _ => false,
    };
    if !amount.is_empty() && !same_amount {
        body.insert("amount".into(), json!(amount));
        body.insert("account".into(), json!(account_path));
    }
    if !date.trim().is_empty() && date.trim() != t.date {
        body.insert("date".into(), json!(date.trim()));
    }
    (!body.is_empty())
        .then(|| Request::patch(format!("/transactions/{}", t.id), Value::Object(body)))
}

// ---- Void ---------------------------------------------------------------------------------------

/// The Void… panel's question.
pub fn void_question(amount: &str, date: &str) -> String {
    format!(
        "Void {amount} on {date}? It will count zero and stay in the register as history; no sync brings it back. Void only a row that should not exist: a real row in the wrong category is recategorized instead."
    )
}

/// Void a row, with the person's note when there is one (server decision 427).
pub fn void_request(t: &Tx, note: &str) -> Request {
    let mut body = json!({"dry_run": false});
    let note = note.trim();
    if !note.is_empty() {
        body["note"] = json!(note);
    }
    Request::post(format!("/transactions/{}/void", t.id), Some(body))
}

/// Accept a reconciliation adjustment as it is, with an optional note.
pub fn accept_request(t: &Tx, note: &str) -> Request {
    let note = note.trim();
    Request::post(
        format!("/transactions/{}/accept-adjustment", t.id),
        (!note.is_empty()).then(|| json!({"note": note})),
    )
}

pub fn accept_question(amount: &str) -> String {
    format!("Accept this adjustment of {amount} as it is? Purser records who accepted it and when.")
}

/// The category cell's write: "Securities trade" is `securities_trade: true`; anything else a
/// category (with the register's account, the side a transfer keeps).
pub fn category_request(t: &Tx, value: &str, account_path: &str) -> Request {
    let body = if value == SECURITIES_TRADE {
        json!({"securities_trade": true})
    } else {
        json!({"category": value, "account": account_path})
    };
    Request::patch(format!("/transactions/{}", t.id), body)
}

/// The row's simple actions (no form): their writes.
pub fn action_request(t: &Tx, action: super::rows::Action) -> Option<Request> {
    use super::rows::Action as A;
    let id = &t.id;
    Some(match action {
        A::Post => Request::post(format!("/transactions/{id}/post"), None),
        A::Restore => Request::post(format!("/transactions/{id}/restore"), None),
        A::Unmerge => {
            let merge_id = t.merge.as_ref()?["merge_id"].as_str()?;
            if merge_id.is_empty()
                || !merge_id
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '-')
            {
                return None;
            }
            Request {
                method: "DELETE",
                path: format!("/merges/{merge_id}"),
                body: None,
            }
        }
        A::Unlink => Request::post(format!("/transactions/{id}/unlink-transfer"), None),
        A::Enter => Request::post(format!("/expected/{id}/enter"), None),
        A::Skip => Request::post(format!("/expected/{id}/skip"), None),
        A::ReverseValue => Request::post(format!("/value-changes/{id}/reverse"), None),
        A::Delete => Request::post(format!("/transactions/{id}/void"), None),
        A::ConfirmCategory => return None,
        A::RecategorizeWithAi => ask_ai_request(id),
        _ => return None,
    })
}

/// Use the register account to identify the correct side of transfers and splits.
pub fn clearing_request(id: &str, account: &str, cleared: bool) -> Request {
    Request::put(
        format!("/transactions/{id}/cleared"),
        json!({"account": account, "cleared": cleared}),
    )
}

/// Ask the AI model about one row (`POST /categorize/ask`).
pub fn ask_ai_request(id: &str) -> Request {
    Request::post(
        "/categorize/ask",
        Some(json!({"transaction_ids": [id], "dry_run": false})),
    )
}

/// The model's answer for one row in a sentence (the web's `askResultText`).
pub fn ask_result_words(result: &Value, names: &Names, credit: bool) -> String {
    let s = |k: &str| result.get(k).and_then(Value::as_str);
    let label = |k: &str| names.value_label(s(k).unwrap_or(""), credit);
    let pct = |k: &str| {
        result
            .get(k)
            .and_then(Value::as_f64)
            .filter(|v| v.is_finite())
            .map(|v| format!("{}%", (v * 100.0).round() as i64))
    };
    let sure = pct("confidence");
    let sure_part = sure
        .as_ref()
        .map(|p| format!(" ({p} sure)"))
        .unwrap_or_default();
    match s("outcome").unwrap_or("") {
        "changed" => format!(
            "AI chose {}{sure_part}. It was {}.",
            label("new_category"),
            label("old_category")
        ),
        "unchanged" => format!(
            "AI agrees with {}{sure_part}. Nothing changed.",
            label("category")
        ),
        "transfer" => "AI identified a possible transfer. Category unchanged.".into(),
        "below_confidence" => format!(
            "AI suggested {} but was {} sure{}. Nothing changed.",
            label("suggested_category"),
            sure.clone().unwrap_or_else(|| "not".into()),
            pct("threshold")
                .map(|n| format!(" and needs {n}"))
                .unwrap_or_default()
        ),
        "no_answer" => "AI gave no usable answer. Nothing changed.".into(),
        "refused" => format!(
            "AI suggested {}, which this transaction cannot take: {}. Nothing changed.",
            label("suggested_category"),
            s("reason").unwrap_or("it was refused")
        ),
        "skipped" => format!(
            "Not sent to the AI: {}.",
            s("reason").unwrap_or("it does not apply to this transaction")
        ),
        _ => format!(
            "Not asked: {}.",
            s("reason").unwrap_or("the provider failed")
        ),
    }
}

// ---- Split lines --------------------------------------------------------------------------------

/// One line of a split.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SplitLine {
    /// A category path, or `[account path]` for an account line.
    pub category: String,
    pub amount: String,
    pub memo: String,
}

/// The split editor: lines that add up to the row's amount.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SplitDraft {
    /// The row's amount (the total to assign), as the register shows it.
    pub total: String,
    pub lines: Vec<SplitLine>,
}

impl SplitDraft {
    /// A new split of `t`: its current category with the whole amount, and an empty line.
    pub fn of(t: &Tx) -> Self {
        let amount = edit_text(t.amount.as_deref());
        SplitDraft {
            total: amount.clone(),
            lines: vec![
                SplitLine {
                    category: t.category_path.clone().unwrap_or_default(),
                    amount,
                    memo: String::new(),
                },
                SplitLine::default(),
            ],
        }
    }

    /// The saved lines of a split row (`GET /transactions/{id}` `split.lines`).
    pub fn from_detail(t: &Tx, detail: &Value) -> Self {
        let lines = detail
            .pointer("/split/lines")
            .and_then(Value::as_array)
            .map(|ls| {
                ls.iter()
                    .map(|l| SplitLine {
                        category: l
                            .get("target")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .into(),
                        amount: edit_text(l.get("amount").and_then(Value::as_str)),
                        memo: l
                            .get("memo")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .into(),
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        if lines.is_empty() {
            return SplitDraft::of(t);
        }
        SplitDraft {
            total: edit_text(t.amount.as_deref()),
            lines,
        }
    }

    /// What is left to assign, in ten-thousandths.
    pub fn left(&self) -> Option<i128> {
        let total = to_units(&self.total)?;
        let mut sum = 0i128;
        for l in self.lines.iter().filter(|l| !l.amount.trim().is_empty()) {
            sum += to_units(&l.amount)?;
        }
        Some(total - sum)
    }

    /// "Left to assign: -$0.10" (the web's words; "—" when an amount is not a number).
    pub fn left_words(&self, currency: &str) -> String {
        match self.left() {
            None => "Left to assign: —".into(),
            Some(u) => format!(
                "Left to assign: {}",
                crate::money::Amount::parse(&from_units(u))
                    .map(|a| a.display_in(currency))
                    .unwrap_or_default()
            ),
        }
    }

    /// Why it cannot be saved yet.
    pub fn problem(&self) -> Option<&'static str> {
        let used: Vec<&SplitLine> = self
            .lines
            .iter()
            .filter(|l| !l.category.is_empty() || !l.amount.trim().is_empty())
            .collect();
        if used.len() < 2 {
            return Some("A split needs at least two lines.");
        }
        if used
            .iter()
            .any(|l| l.category.is_empty() || to_units(&l.amount).is_none_or(|u| u == 0))
        {
            return Some("Each line needs a category or account and an amount.");
        }
        if self.left() != Some(0) {
            return Some("The lines must add up to the transaction's amount.");
        }
        None
    }

    pub fn add_line(&mut self) {
        let left = self.left().filter(|u| *u != 0).map(from_units);
        self.lines.push(SplitLine {
            amount: left.unwrap_or_default(),
            ..SplitLine::default()
        });
    }

    /// "Put the rest on Uncategorized" (the web's `putRest`): what is left goes to
    /// Uncategorized (spending's for money out, income's for money in), added to a line that
    /// already has it, which goes when it comes to zero. False when nothing is left.
    pub fn put_rest(&mut self) -> bool {
        let Some(left) = self.left().filter(|u| *u != 0) else {
            return false;
        };
        let category = if left < 0 {
            "expenses.uncategorized"
        } else {
            "income.uncategorized"
        };
        match self.lines.iter().position(|l| l.category == category) {
            None => self.lines.push(SplitLine {
                category: category.into(),
                amount: from_units(left),
                memo: String::new(),
            }),
            Some(i) => {
                let next = to_units(&self.lines[i].amount).unwrap_or(0) + left;
                if next == 0 {
                    self.lines.remove(i);
                } else {
                    self.lines[i].amount = from_units(next);
                }
            }
        }
        true
    }

    pub fn remove_line(&mut self, i: usize) {
        if self.lines.len() > 2 && i < self.lines.len() {
            self.lines.remove(i);
        }
    }

    /// `PUT /transactions/{id}/split`.
    pub fn request(&self, t: &Tx) -> Request {
        let lines: Vec<Value> = self
            .lines
            .iter()
            .filter(|l| !l.category.is_empty())
            .map(|l| {
                let mut o = json!({"category": l.category, "amount": l.amount.trim()});
                if !l.memo.trim().is_empty() {
                    o["memo"] = json!(l.memo.trim());
                }
                o
            })
            .collect();
        Request {
            method: "PUT",
            path: format!("/transactions/{}/split", t.id),
            body: Some(json!({"lines": lines, "dry_run": false})),
        }
    }

    /// `DELETE /transactions/{id}/split`: back to one category.
    pub fn unsplit(t: &Tx) -> Request {
        Request {
            method: "DELETE",
            path: format!("/transactions/{}/split", t.id),
            body: None,
        }
    }

    /// A line's words for a screen reader.
    pub fn line_label(&self, i: usize, names: &Names) -> String {
        let l = &self.lines[i];
        let what = if l.category.is_empty() {
            "no category".to_string()
        } else {
            names.value_label(&l.category, false)
        };
        format!(
            "Line {}: {what}, {}",
            i + 1,
            if l.amount.is_empty() {
                "no amount"
            } else {
                &l.amount
            }
        )
    }
}

/// The row's memo, set, changed or removed on its own (`PUT /transactions/{id}/memo`,
/// purser#1487): no correction, even on a posted row. None when it did not change.
pub fn memo_request(t: &Tx, memo: &str) -> Option<Request> {
    let memo = memo.trim();
    (memo != t.memo.as_deref().unwrap_or("").trim()).then(|| {
        Request::put(
            format!("/transactions/{}/memo", t.id),
            json!({"memo": if memo.is_empty() { Value::Null } else { json!(memo) }}),
        )
    })
}

/// The transfer pairs a save answered (`SavedTransactionDetail.transfer_candidates`, decision
/// 242), in the candidate list's shape (the web's `savedCandidates`): the saved row on
/// `account`, the other side as the answer names it. The register shows them as the row's
/// Recommended transfer until its card exists (purser#1491).
pub fn saved_candidates(saved: &Value, account: &str) -> Vec<super::wire::TransferCandidate> {
    let s = |k: &str| saved.get(k).and_then(Value::as_str).map(String::from);
    let id = s("id").unwrap_or_default();
    let date = s("date");
    let description = s("description");
    let amount = s("amount")
        .unwrap_or_default()
        .trim_start_matches('-')
        .to_string();
    saved
        .get("transfer_candidates")
        .and_then(Value::as_array)
        .map(|found| {
            found
                .iter()
                .map(|c| {
                    let g = |k: &str| c.get(k).and_then(Value::as_str).map(String::from);
                    let outgoing_id = g("outgoing_id").unwrap_or_default();
                    let incoming_id = g("incoming_id").unwrap_or_default();
                    let mine = (Some(account.to_string()), date.clone(), description.clone());
                    let other = (g("account_name"), g("date"), None);
                    let (out, inc) = if incoming_id == id {
                        (other, mine)
                    } else {
                        (mine, other)
                    };
                    super::wire::TransferCandidate {
                        outgoing_id,
                        incoming_id,
                        amount: amount.clone(),
                        date_gap_days: c.get("days_apart").and_then(Value::as_i64).unwrap_or(0),
                        outgoing_description: out.2,
                        incoming_description: inc.2,
                        outgoing_account_name: out.0,
                        incoming_account_name: inc.0,
                        outgoing_date: out.1,
                        incoming_date: inc.1,
                        suggestion_id: None,
                    }
                })
                .collect()
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_saves_transfer_pairs_are_its_recommendation_at_once() {
        let saved = serde_json::json!({
            "id": "new1", "date": "2026-12-13", "amount": "-250.00",
            "description": "To savings",
            "transfer_candidates": [{"outgoing_id": "new1", "incoming_id": "other9",
                "account_name": "Rainy Day Savings", "account_path": "assets.savings",
                "date": "2026-12-14", "days_apart": 1, "transaction_id": "other9"}]
        });
        let c = saved_candidates(&saved, "Everyday Checking");
        assert_eq!(c.len(), 1);
        let c = &c[0];
        assert_eq!(c.amount, "250.00");
        assert_eq!(
            c.outgoing_account_name.as_deref(),
            Some("Everyday Checking")
        );
        assert_eq!(
            c.incoming_account_name.as_deref(),
            Some("Rainy Day Savings")
        );
        assert_eq!(c.incoming_date.as_deref(), Some("2026-12-14"));
        assert_eq!(c.outgoing_description.as_deref(), Some("To savings"));
        assert_eq!(c.date_gap_days, 1);
        assert!(saved_candidates(&serde_json::json!({"id": "x"}), "A").is_empty());
    }

    use super::*;

    fn account(fed: bool) -> AccountDetail {
        AccountDetail {
            id: "a1".into(),
            name: "Everyday Checking".into(),
            path: "assets.checking".into(),
            account_type: "checking".into(),
            feed_provider: fed.then(|| "simplefin".into()),
            ..AccountDetail::default()
        }
    }

    fn savings(fed: bool) -> Named {
        Named {
            id: "a2".into(),
            name: "Rainy Day Savings".into(),
            path: "assets.savings".into(),
            feed_provider: fed.then(|| "simplefin".into()),
            ..Named::default()
        }
    }

    #[test]
    fn marking_names_the_register_side_in_both_directions() {
        for cleared in [true, false] {
            let r = clearing_request("tx1", "a1", cleared);
            assert_eq!(r.method, "PUT");
            assert_eq!(r.path, "/transactions/tx1/cleared");
            assert_eq!(r.body, Some(json!({"account":"a1","cleared":cleared})));
        }
    }

    #[test]
    fn a_manual_transaction_waits_or_posts() {
        let mut d = AddDraft::new("2026-12-13");
        d.category = "expenses.dining".into();
        d.amount = "12.50".into();
        d.payee = " Contoso Coffee ".into();
        let r = d.request(&account(true), &[], "2026-12-13");
        assert_eq!(r.path, "/transactions");
        let b = r.body.unwrap();
        assert_eq!(b["amount"], "-12.50");
        assert_eq!(b["status"], "pending");
        assert_eq!(b["payee"], "Contoso Coffee");
        assert!(b.get("description").is_none());
        assert!(
            d.help(&account(true), &[])
                .starts_with("The manual transaction counts")
        );
        // Dated ahead: a plan.
        d.date = "2026-12-20".into();
        d.money_in = true;
        let b = d.request(&account(true), &[], "2026-12-13").body.unwrap();
        assert_eq!(
            (b["status"].as_str(), b["amount"].as_str()),
            (Some("expected"), Some("12.50"))
        );
        assert_eq!(
            d.outcome(&account(true), &[], "2026-12-13"),
            (true, true, false)
        );
    }

    #[test]
    fn a_manual_transaction_on_a_loan_or_property_never_waits() {
        // Its feed reports a balance: no bank row has to come (purser#1660).
        for kind in ["loan", "property"] {
            let mut here = account(true);
            here.account_type = kind.into();
            let mut d = AddDraft::new("2026-12-13");
            d.category = "expenses.dining".into();
            d.amount = "100".into();
            assert_eq!(d.mode(&here, &[]), Some(EntryMode::Posts), "{kind}");
            assert_eq!(
                d.help(&here, &[]),
                "The manual transaction counts from its date."
            );
            assert_eq!(d.outcome(&here, &[], "2026-12-13"), (false, false, false));
        }
    }

    #[test]
    fn transfer_status_and_hint_follow_the_bank_rows_in_either_direction() {
        let mut draft = AddDraft::new("2026-12-13");
        draft.category = "[assets.savings]".into();
        draft.amount = "100".into();
        for kind in ["loan", "property"] {
            for (here, there, status, hint) in [
                (
                    "checking",
                    kind,
                    "pending",
                    "Only Everyday Checking's bank sends a transaction",
                ),
                (
                    kind,
                    "savings",
                    "pending",
                    "Only Rainy Day Savings's bank sends a transaction",
                ),
                (
                    kind,
                    kind,
                    "posted",
                    "Neither account's bank sends a transaction",
                ),
                (
                    "checking",
                    "savings",
                    "expected",
                    "Both accounts have a bank feed",
                ),
            ] {
                let mut source = account(true);
                source.account_type = here.into();
                let mut other = savings(true);
                other.account_type = there.into();
                let accounts = [other];
                assert!(draft.help(&source, &accounts).starts_with(hint));
                let request = draft.request(&source, &accounts, "2026-12-13");
                assert_eq!(request.body.unwrap()["status"], status, "{here} to {there}");
            }
        }
    }

    #[test]
    fn a_transfer_says_how_it_counts() {
        let mut d = AddDraft::new("2026-12-13");
        d.category = "[assets.savings]".into();
        d.amount = "100".into();
        let accts = [savings(false)];
        assert_eq!(d.mode(&account(true), &accts), Some(EntryMode::OneSide));
        assert!(
            d.help(&account(true), &accts)
                .starts_with("Only Everyday Checking's bank sends a transaction for this transfer")
        );
        let b = d
            .request(&account(true), &accts, "2026-12-13")
            .body
            .unwrap();
        assert_eq!(b["from_account"], "assets.checking");
        assert_eq!(b["to_account"], "assets.savings");
        assert_eq!(b["status"], "pending");
        assert_eq!(
            d.mode(&account(true), &[]),
            None,
            "the other account is not known yet"
        );
        assert!(!d.can_save(&account(true), &[]));
        d.amount = "-5".into();
        assert!(
            d.help(&account(false), &[savings(false)])
                .ends_with("without a sign.")
        );
    }

    #[test]
    fn edits_send_only_what_changed() {
        let t = Tx {
            id: "t1".into(),
            date: "2026-12-10".into(),
            payee: Some("Contoso Coffee".into()),
            amount: Some("-4.5000".into()),
            ..Tx::default()
        };
        let mut e = EditDraft::of(&t);
        assert_eq!(e.amount, "-4.50");
        assert!(e.request(&t, "assets.checking").is_none());
        e.payee = "Fourth Coffee".into();
        let b = e.request(&t, "assets.checking").unwrap().body.unwrap();
        assert_eq!(b, json!({"payee": "Fourth Coffee"}));
        e.amount = "-5".into();
        let b = e.request(&t, "assets.checking").unwrap().body.unwrap();
        assert_eq!(b["amount"], "-5");
        assert_eq!(b["account"], "assets.checking");
        // The override, likewise.
        assert!(override_request(&t, "-4.50", "2026-12-10", "assets.checking").is_none());
        let o = override_request(&t, "-4.50", "2026-12-11", "x").unwrap();
        assert_eq!(o.body.unwrap(), json!({"date": "2026-12-11"}));
    }

    #[test]
    fn a_void_sends_only_a_note_that_says_something() {
        let t = Tx {
            id: "t1".into(),
            ..Tx::default()
        };
        let sent = |note: &str| void_request(&t, note).body.unwrap();
        assert_eq!(sent("  "), json!({"dry_run": false}));
        assert_eq!(
            sent(" Bank test row "),
            json!({"dry_run": false, "note": "Bank test row"})
        );
    }

    #[test]
    fn a_split_adds_up_exactly() {
        let t = Tx {
            id: "t1".into(),
            amount: Some("-100.00".into()),
            category_path: Some("expenses.groceries".into()),
            ..Tx::default()
        };
        let mut s = SplitDraft::of(&t);
        assert_eq!(s.problem(), Some("A split needs at least two lines."));
        s.lines[0].amount = "-60.10".into();
        s.lines[1].category = "expenses.household".into();
        s.lines[1].amount = "-39.80".into();
        assert_eq!(s.left_words("USD"), "Left to assign: -$0.10");
        assert_eq!(
            s.problem(),
            Some("The lines must add up to the transaction's amount.")
        );
        s.lines[1].amount = "-39.90".into();
        assert_eq!(s.problem(), None);
        assert_eq!(s.left_words("USD"), "Left to assign: $0.00");
        let b = s.request(&t).body.unwrap();
        assert_eq!(b["lines"].as_array().unwrap().len(), 2);
        assert_eq!(b["lines"][1]["amount"], "-39.90");
    }

    #[test]
    fn amounts_are_checked_as_decimals() {
        assert!(positive_amount("25.00"));
        assert!(positive_amount("0.0001"));
        assert!(!positive_amount("0"));
        assert!(!positive_amount("-1"));
        assert!(!positive_amount("1.23456"));
        assert!(signed_amount("-12.5"));
        assert!(!signed_amount("abc"));
    }

    #[test]
    fn the_rest_goes_on_uncategorized_as_the_webs_put_rest() {
        let line = |c: &str, a: &str| SplitLine {
            category: c.into(),
            amount: a.into(),
            memo: String::new(),
        };
        let mut d = SplitDraft {
            total: "-100.00".into(),
            lines: vec![line("expenses.dining", "-60.00"), line("", "")],
        };
        assert!(d.put_rest());
        assert_eq!(d.lines.last().unwrap().category, "expenses.uncategorized");
        assert_eq!(d.left(), Some(0));
        assert!(!d.put_rest(), "nothing left");
        // Added to the line that has it.
        d.lines[0].amount = "-40.00".into();
        assert!(d.put_rest());
        assert_eq!(d.left(), Some(0));
        assert_eq!(
            d.lines
                .iter()
                .filter(|l| l.category == "expenses.uncategorized")
                .count(),
            1
        );
        // Money in: income's Uncategorized.
        let mut d = SplitDraft {
            total: "50.00".into(),
            lines: vec![line("income.salary", "20.00")],
        };
        assert!(d.put_rest());
        assert_eq!(d.lines[1].category, "income.uncategorized");
    }
}
