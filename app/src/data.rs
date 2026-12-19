//! Register rows as the app holds them, and what a screen reader hears for one.

use crate::money::Amount;
use serde::Deserialize;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cleared {
    /// Posted by the bank.
    Cleared,
    /// Pending at the bank.
    Pending,
    /// Entered or imported, not yet seen at the bank.
    NotCleared,
}

impl Cleared {
    pub fn from_status(status: &str) -> Self {
        match status {
            "posted" => Cleared::Cleared,
            "pending" => Cleared::Pending,
            _ => Cleared::NotCleared,
        }
    }

    pub fn words(self) -> &'static str {
        match self {
            Cleared::Cleared => "cleared",
            Cleared::Pending => "pending",
            Cleared::NotCleared => "not cleared",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    /// The transaction's id (`TransactionOut.id`): how a live update finds the row, and what
    /// the agent's anchors, pins and highlights key on.
    pub id: String,
    /// ISO date, `2026-12-13`.
    pub date: String,
    pub payee: String,
    pub amount: Amount,
    pub cleared: Cleared,
}

impl Row {
    pub fn date_short(&self) -> String {
        date_words(&self.date, true).unwrap_or_else(|| self.date.clone())
    }

    /// The anchor chip's words (the web app's `transactionLabel`): "Transaction · Northwind
    /// Grocers · −$96.42 · Nov 22, 2026".
    pub fn anchor_label(&self) -> String {
        format!(
            "Transaction · {} · {} · {}",
            self.payee,
            self.amount.display().replacen('-', "−", 1),
            self.date_short()
        )
    }

    /// The anchor chip's words in the account's currency.
    pub fn anchor_label_in(&self, currency: &str) -> String {
        if currency.eq_ignore_ascii_case("USD") {
            return self.anchor_label();
        }
        format!(
            "Transaction · {} · {} · {}",
            self.payee,
            self.amount.display_in(currency).replacen('-', "−", 1),
            self.date_short()
        )
    }

    /// The accessible name: payee, amount, date, cleared state (DESIGN.md §10 gate).
    pub fn accessible_label(&self) -> String {
        format!(
            "{}, {}, {}, {}",
            self.payee,
            self.amount.spoken(),
            date_words(&self.date, false).unwrap_or_else(|| self.date.clone()),
            self.cleared.words()
        )
    }
}

const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

/// `2026-12-13` -> `Dec 13, 2026` (short) or `December 13, 2026`.
pub fn date_words(iso: &str, short: bool) -> Option<String> {
    let mut it = iso.splitn(3, '-');
    let y: u32 = it.next()?.parse().ok()?;
    let m: usize = it.next()?.parse().ok()?;
    let d: u32 = it.next()?.get(..2)?.parse().ok()?;
    let name = MONTHS.get(m.checked_sub(1)?)?;
    let name = if short { &name[..3] } else { name };
    Some(format!("{name} {d}, {y}"))
}

/// One item of `GET /transactions` (`TransactionOut`), the fields the register shows.
#[derive(Debug, Deserialize)]
pub struct ApiTransaction {
    pub id: String,
    pub date: String,
    pub payee: Option<String>,
    pub description: Option<String>,
    pub amount: String,
    pub status: String,
}

impl ApiTransaction {
    pub fn into_row(self) -> Option<Row> {
        Some(Row {
            id: self.id,
            payee: self
                .payee
                .or(self.description)
                .unwrap_or_else(|| "(no payee)".into()),
            amount: Amount::parse(&self.amount)?,
            cleared: Cleared::from_status(&self.status),
            date: self.date,
        })
    }
}

/// The id of synthetic row `i` of an `n`-row synthetic register. The first group names `n`, so
/// the row can be rebuilt from its id alone ([`synthetic_by_id`]), as the fake server does.
pub fn synthetic_id(i: usize, n: usize) -> String {
    format!("{n:08x}-5e5e-4000-8000-{i:012x}")
}

/// Synthetic row by its id, if the id is one of [`synthetic_id`]'s.
pub fn synthetic_by_id(id: &str) -> Option<Row> {
    let mut parts = id.split('-');
    let n = usize::from_str_radix(parts.next()?, 16).ok()?;
    if parts.next()? != "5e5e" {
        return None;
    }
    let i = usize::from_str_radix(parts.nth(2)?, 16).ok()?;
    (i < n).then(|| synthetic_row(i, n))
}

/// Deterministic synthetic rows for running without a server (offline frame timing).
pub fn synthetic_rows(n: usize) -> Vec<Row> {
    (0..n).map(|i| synthetic_row(i, n)).collect()
}

/// Row `i` of an `n`-row synthetic register, newest first.
pub fn synthetic_row(i: usize, n: usize) -> Row {
    const PAYEES: [&str; 6] = [
        "Northwind Grocers",
        "Contoso Coffee",
        "Fabrikam Fuel",
        "Litware Books",
        "Example Corp Payroll",
        "Lucerne Utilities",
    ];
    // SplitMix64 of the index: any row can be made on its own.
    let mut z = (0x2026_1213u64 ^ i as u64).wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    let seed = z ^ (z >> 31);
    let cents = (seed >> 33) % 25_000;
    let payee = PAYEES[(seed >> 13) as usize % PAYEES.len()];
    let sign = if payee.ends_with("Payroll") { "" } else { "-" };
    let day = 3650 - (i * 3650 / n.max(1));
    Row {
        id: synthetic_id(i, n),
        date: format!(
            "20{:02}-{:02}-{:02}",
            16 + day / 365,
            1 + (day / 31) % 12,
            1 + day % 28
        ),
        payee: payee.to_string(),
        amount: Amount::parse(&format!("{sign}{}.{:02}", cents / 100, cents % 100))
            .expect("synthetic amount parses"),
        cleared: if i < 10 {
            Cleared::NotCleared
        } else {
            Cleared::Cleared
        },
    }
}

/// A register row again from `GET /transactions/{id}` (`TransactionDetail`), after a live change.
/// The detail's amount is not account-relative, so the row's amount is the sum of its postings to
/// this account; without them it keeps the amount it had.
pub fn row_from_detail(
    v: &serde_json::Value,
    account_id: Option<&str>,
    previous: &Row,
) -> Option<Row> {
    let s = |k: &str| v.get(k).and_then(serde_json::Value::as_str);
    let mut amount = None;
    if let (Some(acct), Some(postings)) = (account_id, v.get("postings").and_then(|p| p.as_array()))
    {
        let mine: Vec<&str> = postings
            .iter()
            .filter(|p| p.get("account_id").and_then(|a| a.as_str()) == Some(acct))
            .filter_map(|p| p.get("amount").and_then(|a| a.as_str()))
            .collect();
        if !mine.is_empty() {
            amount = crate::model::sum_decimal(mine).and_then(|a| Amount::parse(&a));
        }
    }
    if amount.is_none() && v.get("postings").is_none() {
        // The fake server answers the register's own shape.
        amount = s("amount").and_then(Amount::parse);
    }
    Some(Row {
        id: previous.id.clone(),
        date: s("date")
            .map(String::from)
            .unwrap_or_else(|| previous.date.clone()),
        payee: s("payee")
            .or_else(|| s("description"))
            .map(String::from)
            .unwrap_or_else(|| previous.payee.clone()),
        // The same value written differently (`-259.87`, `-259.8700`) is no change.
        amount: match amount {
            Some(a) if same_value(&a, &previous.amount) => previous.amount.clone(),
            Some(a) => a,
            None => previous.amount.clone(),
        },
        cleared: s("status")
            .map(Cleared::from_status)
            .unwrap_or(previous.cleared),
    })
}

fn same_value(a: &Amount, b: &Amount) -> bool {
    use std::str::FromStr as _;
    match (
        rust_decimal::Decimal::from_str(&a.decimal()),
        rust_decimal::Decimal::from_str(&b.decimal()),
    ) {
        (Ok(x), Ok(y)) => x == y,
        _ => a == b,
    }
}

/// A row as `GET /transactions/{id}` answers it (the fake server's ledger).
pub fn row_json(row: &Row) -> serde_json::Value {
    serde_json::json!({
        "id": row.id,
        "date": row.date,
        "payee": row.payee,
        "description": null,
        "amount": row.amount.decimal(),
        "status": match row.cleared {
            Cleared::Cleared => "posted",
            Cleared::Pending => "pending",
            Cleared::NotCleared => "expected",
        },
    })
}
