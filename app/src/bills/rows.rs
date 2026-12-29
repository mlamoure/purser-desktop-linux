//! What the Bills & income table shows, from the server's reads: schedules grouped under their
//! accounts (a transfer under both of its accounts), and each row's words, as the web page
//! (`pages/Schedules.tsx`) says them. No figure is computed here beyond a sign flip for a
//! transfer's other side; money stays a decimal string.

use super::api::{Account, Certainty, Instance, Schedule};
use super::cadence::cadence_label;
use super::dates::format_date;
use crate::money::Amount;

/// The estimate mark ("≈ −$95.00"), heard as "estimated".
pub const ESTIMATE_MARK: &str = "≈";

/// The Show status choice.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StatusFilter {
    Active,
    Paused,
    Ended,
    All,
}

impl StatusFilter {
    pub const ALL: [StatusFilter; 4] = [
        StatusFilter::Active,
        StatusFilter::Paused,
        StatusFilter::Ended,
        StatusFilter::All,
    ];

    pub fn key(self) -> &'static str {
        match self {
            StatusFilter::Active => "active",
            StatusFilter::Paused => "paused",
            StatusFilter::Ended => "ended",
            StatusFilter::All => "all",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            StatusFilter::Active => "Active",
            StatusFilter::Paused => "Paused",
            StatusFilter::Ended => "Ended",
            StatusFilter::All => "All",
        }
    }

    pub fn from_key(k: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|s| s.key() == k)
    }

    /// The `GET /schedules` query: `status=<it>`, or none for All.
    pub fn query(self) -> Vec<(&'static str, &'static str)> {
        match self {
            StatusFilter::All => Vec::new(),
            s => vec![("status", s.key())],
        }
    }

    /// The empty card's words.
    pub fn empty_words(self) -> String {
        let which = match self {
            StatusFilter::All => String::new(),
            s => format!("{} ", s.key()),
        };
        format!(
            "No {which}scheduled transactions yet — create one, or run detection and accept what Purser finds."
        )
    }
}

/// A schedule as one account sees it: a transfer's other side is `mirror`, in that account's
/// sign.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub schedule: Schedule,
    pub mirror: bool,
    pub other: Option<Account>,
}

impl Row {
    /// Unique on the page: a transfer is listed twice.
    pub fn key(&self, account_id: &str) -> String {
        format!("{account_id}:{}", self.schedule.id)
    }
}

/// One account's card.
#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    pub account: Account,
    pub rows: Vec<Row>,
}

impl Group {
    /// "3 scheduled · next due Dec 18, 2026".
    pub fn summary(&self) -> String {
        let next = self
            .rows
            .iter()
            .filter_map(|r| r.schedule.next_due.as_deref())
            .min();
        match next {
            Some(d) => format!(
                "{} scheduled · next due {}",
                self.rows.len(),
                format_date(Some(d))
            ),
            None => format!("{} scheduled", self.rows.len()),
        }
    }
}

/// Group schedules under their accounts (real accounts only), each sorted by next due then name,
/// the accounts by name.
pub fn group_by_account(schedules: &[Schedule], accounts: &[Account]) -> Vec<Group> {
    let by_id = |id: &str| accounts.iter().find(|a| a.id == id).cloned();
    let mut groups: Vec<(String, Vec<Row>)> = Vec::new();
    let mut push = |id: &str, row: Row| match groups.iter_mut().find(|(g, _)| g == id) {
        Some((_, rows)) => rows.push(row),
        None => groups.push((id.to_string(), vec![row])),
    };
    for s in schedules {
        let other = s.counterparty_account_id.as_deref().and_then(by_id);
        push(
            &s.account_id,
            Row {
                schedule: s.clone(),
                mirror: false,
                other,
            },
        );
        if let Some(cp) = &s.counterparty_account_id {
            push(
                cp,
                Row {
                    schedule: s.clone(),
                    mirror: true,
                    other: by_id(&s.account_id),
                },
            );
        }
    }
    let due = |r: &Row| {
        r.schedule
            .next_due
            .clone()
            .unwrap_or_else(|| "9999-12-31".into())
    };
    let mut out: Vec<Group> = groups
        .into_iter()
        .filter_map(|(id, mut rows)| {
            let account = by_id(&id)?;
            rows.sort_by(|a, b| {
                due(a)
                    .cmp(&due(b))
                    .then_with(|| a.schedule.name.cmp(&b.schedule.name))
            });
            Some(Group { account, rows })
        })
        .collect();
    out.sort_by(|a, b| a.account.name.cmp(&b.account.name));
    out
}

/// The decimal string with its sign flipped ("380.00" → "-380.00"), never through a float.
pub fn negate(value: &str) -> String {
    let v = value.trim();
    match Amount::parse(v) {
        None => v.to_string(),
        Some(_) if is_zero(v) => v.trim_start_matches(['+', '-']).to_string(),
        Some(a) => {
            let body = v.trim_start_matches(['+', '-']);
            if a.is_negative() {
                body.to_string()
            } else {
                format!("-{body}")
            }
        }
    }
}

fn is_zero(v: &str) -> bool {
    v.trim_start_matches(['+', '-'])
        .bytes()
        .all(|b| b == b'0' || b == b'.')
}

/// -1, 0 or 1 by the decimal string's sign.
pub fn sign(value: &str) -> i8 {
    match Amount::parse(value) {
        None => 0,
        Some(_) if is_zero(value.trim()) => 0,
        Some(a) if a.is_negative() => -1,
        Some(_) => 1,
    }
}

/// An amount for display ("-$1,500.00"); "—" for none; a malformed one as it is.
pub fn money(value: Option<&str>) -> String {
    match value {
        None => "—".into(),
        Some(v) if v.trim().is_empty() => "—".into(),
        Some(v) => Amount::parse(v)
            .map(|a| a.display())
            .unwrap_or_else(|| v.to_string()),
    }
}

/// An amount for speech ("minus $1,500.00").
pub fn money_spoken(value: Option<&str>) -> String {
    match value.and_then(Amount::parse) {
        Some(a) => a.spoken(),
        None => money(value),
    }
}

/// "≈ −$95.00" (a typographic minus, as the web shows an estimate).
pub fn estimate(value: Option<&str>) -> String {
    let t = money(value);
    if t == "—" {
        return t;
    }
    format!("{ESTIMATE_MARK} {}", t.replacen('-', "\u{2212}", 1))
}

/// The leaf of a path, as words: "expenses.dining.coffee_shops" → "Coffee shops".
pub fn path_leaf_label(path: &str) -> String {
    let leaf = path.rsplit('.').find(|s| !s.is_empty()).unwrap_or(path);
    let words = leaf.replace(['_', '-'], " ");
    let mut c = words.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}

/// Category path → name, from `GET /categories` (a path the list lacks reads as its leaf).
pub fn category_name(categories: &[Account], path: &str) -> String {
    categories
        .iter()
        .find(|c| c.path == path)
        .map(|c| c.name.clone())
        .unwrap_or_else(|| path_leaf_label(path))
}

/// Where an estimate comes from (`AMOUNT_BASIS_LABELS`).
pub fn amount_basis_label(basis: &str) -> String {
    match basis {
        "fixed" => "fixed".into(),
        "last" => "last amount".into(),
        "rolling_avg_3" => "3-payment average".into(),
        "rolling_avg_12" => "12-payment average".into(),
        "counterparty_balance" => "current balance".into(),
        "override" => "your amount".into(),
        "statement" => "statement balance".into(),
        "statement_close" => "closed statement".into(),
        "cycle_projection" => "next statement (projected)".into(),
        "cycle_to_date" => "spending so far".into(),
        "statement_average" => "average statement".into(),
        "same_cycle_last_year" => "same statement last year".into(),
        other => other.replace('_', " "),
    }
}

/// A row's words, as shown and as heard.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Labels {
    pub is_transfer: bool,
    /// The row's name: a transfer by its other account, else the payee, else the category,
    /// else the account. Never the memo.
    pub who: String,
    pub category: String,
    pub cadence: String,
    pub due: String,
    pub status: String,
    /// "-$1,500.00", "≈ −$95.00", "pays balance", "from history".
    pub amount: String,
    pub amount_spoken: String,
    pub estimated: bool,
    /// Where an estimate comes from, for the hover and the accessible description.
    pub amount_title: Option<String>,
}

impl Labels {
    /// The row's accessible name.
    pub fn spoken(&self) -> String {
        format!(
            "{}, {}, {}, {}, next due {}, {}",
            self.who, self.amount_spoken, self.category, self.cadence, self.due, self.status
        )
    }

    /// The fields that glow when they change, by name.
    pub fn fields(&self) -> [(&'static str, &str); 6] {
        [
            ("who", &self.who),
            ("amount", &self.amount),
            ("category", &self.category),
            ("cadence", &self.cadence),
            ("due", &self.due),
            ("status", &self.status),
        ]
    }
}

pub fn labels(row: &Row, account_name: &str, categories: &[Account]) -> Labels {
    let s = &row.schedule;
    let is_transfer = s.counterparty_account_id.is_some();
    let other = row
        .other
        .as_ref()
        .map(|a| a.name.clone())
        .unwrap_or_else(|| "another account".into());
    let who = if is_transfer {
        if row.mirror {
            format!("Transfer from {other}")
        } else {
            format!("Transfer to {other}")
        }
    } else if let Some(p) = s.payee.as_deref().filter(|p| !p.is_empty()) {
        p.to_string()
    } else if let Some(c) = &s.category_path {
        category_name(categories, c)
    } else {
        account_name.to_string()
    };
    let amount = if row.mirror {
        s.amount.as_deref().map(negate)
    } else {
        s.amount.clone()
    };
    let estimated = s.amount_type == "estimated";
    let (amount_text, amount_spoken) = if estimated {
        if s.estimate_basis.as_deref() == Some("counterparty_balance") {
            ("pays balance".to_string(), "pays balance".to_string())
        } else if amount.is_some() {
            (
                estimate(amount.as_deref()),
                format!("estimated {}", money_spoken(amount.as_deref())),
            )
        } else {
            ("from history".into(), "from history".into())
        }
    } else {
        (money(amount.as_deref()), money_spoken(amount.as_deref()))
    };
    let amount_title = estimated.then(|| match &s.estimate_basis {
        Some(b) => format!("Estimated from the {}", amount_basis_label(b)),
        None => "Estimated from history".into(),
    });
    let category = if is_transfer {
        "Transfer".to_string()
    } else {
        s.category_path
            .as_deref()
            .map(|c| category_name(categories, c))
            .unwrap_or_else(|| "—".into())
    };
    Labels {
        is_transfer,
        who,
        category,
        cadence: cadence_label(&s.rrule, Some(&s.dtstart)),
        due: format_date(s.next_due.as_deref()),
        status: s.status.clone(),
        amount: amount_text,
        amount_spoken,
        estimated,
        amount_title,
    }
}

/// Whether the row is a payment to a credit card (the occurrences offer Statement).
pub fn card_payment(s: &Schedule, accounts: &[Account]) -> bool {
    s.counterparty_account_id.as_deref().is_some_and(|cp| {
        accounts
            .iter()
            .any(|a| a.id == cp && a.account_type == "credit_card")
    })
}

// ---- occurrences -------------------------------------------------------------------------------

/// An occurrence's status words: "Entered", "overdue", or none.
pub fn occurrence_status(i: &Instance) -> Option<&'static str> {
    if i.status == "pending" {
        Some("Entered")
    } else if i.overdue {
        Some("overdue")
    } else {
        None
    }
}

/// Where an occurrence's amount comes from, when it is worth a badge.
pub fn basis_badge(i: &Instance) -> Option<String> {
    match i.basis.as_str() {
        // The statement's balance is on the badge, not only behind a hover (the web's hint).
        "statement" => Some({
            let mut b = match &i.statement_date {
                Some(d) => format!("statement · closed {}", format_date(Some(d))),
                None => "statement".into(),
            };
            if let Some(balance) = i.statement_balance.as_deref() {
                b.push_str(&format!(" · balance {}", money(Some(balance))));
            }
            b
        }),
        _ if i.pinned => Some("pinned".into()),
        "counterparty_balance" => Some("current balance".into()),
        "statement_close" => Some("closed statement".into()),
        "cycle_projection" => Some("projected statement".into()),
        "cycle_to_date" | "statement_average" | "same_cycle_last_year" => {
            Some(amount_basis_label(&i.basis))
        }
        _ => None,
    }
}

/// The certainty badge ("Estimate", "Confirmed upcoming", …) with what is estimated.
pub fn certainty_label(c: &Certainty) -> String {
    let base = match c.status.as_str() {
        "estimated" => "Estimate",
        "confirmed" => "Confirmed upcoming",
        "pending_review" => "Match awaiting review",
        "matched" => "Matched actual",
        "matched_pending" => "Matched pending bank entry",
        other => other,
    };
    let mut s = base.to_string();
    if c.amount_estimated {
        s.push_str(" · amount estimated");
    }
    if c.date_estimated {
        s.push_str(" · date estimated");
    }
    s
}

/// Where a certainty's amount or date comes from, in words: the schedule's own rule, how the
/// estimate is worked out ([`amount_basis_label`]), or the evidence a person or agent recorded.
pub fn certainty_source(code: &str) -> String {
    match code {
        "recurrence_rule" => "the schedule's repeat rule".into(),
        "fixed" => "the schedule's fixed amount".into(),
        "statement_cycle" => "the card's statement cycle".into(),
        "account_leg_removed" => "the entry no longer has this account".into(),
        other => amount_basis_label(other),
    }
}

/// The certainty's details, one line each, as the web's expanded certainty shows them.
pub fn certainty_details(c: &Certainty) -> Vec<String> {
    let dim = |name: &str, d: &super::api::Dimension| {
        format!(
            "{name}: {} · {} · as of {}. {}",
            d.state,
            certainty_source(&d.source),
            d.as_of
                .as_deref()
                .map(|a| format_date(Some(a)))
                .unwrap_or_else(|| "not recorded".into()),
            d.note.clone().unwrap_or_default()
        )
        .trim_end()
        .to_string()
    };
    let mut out = vec![dim("Amount", &c.amount), dim("Date", &c.date)];
    if let Some(o) = &c.original {
        out.push(format!(
            "{}: {} on {} · {}",
            if o.backfilled {
                "First retained snapshot"
            } else {
                "Original estimate"
            },
            money(Some(&o.amount)),
            format_date(Some(&o.date)),
            certainty_source(&o.amount_basis)
        ));
    }
    if let Some(a) = &c.actual {
        let mut line = format!(
            "Linked {} transaction: {} on {}.",
            a.status,
            money(a.amount.as_deref()),
            format_date(Some(&a.date))
        );
        if let Some(v) = &a.variance {
            let shown = money(Some(&v.amount));
            let signed = if sign(&v.amount) > 0 {
                format!("+{shown}")
            } else {
                shown
            };
            line.push_str(&format!(
                " Difference from original: {signed}; {} days (positive means later).",
                v.days
            ));
        }
        out.push(line);
    }
    if c.status == "pending_review" {
        out.push("This is a proposed match, not confirmation. Its bank movement already contributes to the forecast where applicable.".into());
    }
    out
}

/// An occurrence's accessible name: "Dec 18, 2026, minus $1,500.00, overdue".
pub fn occurrence_spoken(i: &Instance) -> String {
    let mut parts = vec![
        format_date(Some(&i.date)),
        money_spoken(i.amount.as_deref()),
    ];
    if let Some(slot) = i.occurrence_date.as_deref().filter(|s| *s != i.date) {
        parts.push(format!("slot {}", format_date(Some(slot))));
    }
    if let Some(s) = occurrence_status(i) {
        parts.push(s.into());
    }
    if let Some(b) = basis_badge(i) {
        parts.push(b);
    }
    if let Some(c) = &i.certainty {
        parts.push(certainty_label(c));
    }
    parts.join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn certainty_details_say_where_a_value_comes_from_in_words() {
        let c: Certainty = serde_json::from_value(serde_json::json!({
            "status": "estimated",
            "amount": {"state": "estimated", "source": "rolling_avg_3", "as_of": "2026-12-24"},
            "date": {"state": "confirmed", "source": "recurrence_rule"},
            "original": {"amount": "-95.0000", "amount_basis": "statement_cycle", "date": "2027-01-04"}
        }))
        .unwrap();
        let lines = certainty_details(&c);
        assert_eq!(
            lines[0],
            "Amount: estimated · 3-payment average · as of Dec 24, 2026."
        );
        assert_eq!(
            lines[1],
            "Date: confirmed · the schedule's repeat rule · as of not recorded."
        );
        assert_eq!(
            lines[2],
            "Original estimate: -$95.00 on Jan 4, 2027 · the card's statement cycle"
        );
    }

    #[test]
    fn spending_so_far_is_named_wherever_an_amount_says_its_basis() {
        assert_eq!(amount_basis_label("cycle_to_date"), "spending so far");
        let i: Instance = serde_json::from_value(serde_json::json!({
            "transaction_id": "t1", "amount": "-310.25", "basis": "cycle_to_date",
            "date": "2027-01-25", "occurrence_date": "2027-01-25", "overdue": false,
            "pinned": false, "status": "expected"
        }))
        .unwrap();
        assert_eq!(basis_badge(&i).as_deref(), Some("spending so far"));
        assert!(occurrence_spoken(&i).contains("spending so far"));
    }

    pub fn schedule(id: &str, account: &str) -> Schedule {
        serde_json::from_value(serde_json::json!({
            "id": id, "account_id": account, "amount": "-1500.00", "amount_match": "exact",
            "amount_type": "fixed", "autopost_policy": "auto_post", "currency": "USD",
            "dtstart": "2026-01-01", "ended_at": null, "estimate_basis": null,
            "name": "Rent", "next_due": "2027-01-01", "rrule": "FREQ=MONTHLY;BYMONTHDAY=1",
            "source": "user", "status": "active", "payee": "Example Property Co",
            "category_path": "expenses.housing.rent"
        }))
        .unwrap()
    }

    fn account(id: &str, name: &str, t: &str) -> Account {
        serde_json::from_value(serde_json::json!({
            "id": id, "name": name, "path": format!("assets.{id}"), "type": t, "is_virtual": false,
            "closed_at": null, "currency": "USD"
        }))
        .unwrap()
    }

    #[test]
    fn a_transfer_is_listed_under_both_accounts() {
        let mut t = schedule("t", "a");
        t.counterparty_account_id = Some("b".into());
        t.payee = None;
        t.amount = Some("-200.00".into());
        let accounts = vec![
            account("b", "Rewards Card", "credit_card"),
            account("a", "Everyday Checking", "checking"),
        ];
        let groups = group_by_account(&[schedule("r", "a"), t], &accounts);
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].account.name, "Everyday Checking");
        assert_eq!(groups[0].rows.len(), 2);
        let card = &groups[1];
        assert_eq!(card.account.name, "Rewards Card");
        let l = labels(&card.rows[0], &card.account.name, &[]);
        assert_eq!(l.who, "Transfer from Everyday Checking");
        assert_eq!(l.amount, "$200.00");
        assert_eq!(l.category, "Transfer");
        assert!(card_payment(&card.rows[0].schedule, &accounts));
        assert_eq!(groups[0].summary(), "2 scheduled · next due Jan 1, 2027");
    }

    #[test]
    fn row_words_follow_the_web() {
        let accounts = vec![account("a", "Everyday Checking", "checking")];
        let mut s = schedule("r", "a");
        let row = |s: &Schedule| Row {
            schedule: s.clone(),
            mirror: false,
            other: None,
        };
        let l = labels(&row(&s), "Everyday Checking", &[]);
        assert_eq!(l.who, "Example Property Co");
        assert_eq!(l.amount, "-$1,500.00");
        assert_eq!(l.amount_spoken, "minus $1,500.00");
        assert_eq!(l.category, "Rent");
        assert_eq!(l.cadence, "monthly on the 1");
        s.payee = None;
        s.amount_type = "estimated".into();
        s.estimate_basis = Some("rolling_avg_3".into());
        let l = labels(&row(&s), "Everyday Checking", &accounts);
        assert_eq!(l.who, "Rent");
        assert_eq!(l.amount, "≈ \u{2212}$1,500.00");
        assert_eq!(l.amount_spoken, "estimated minus $1,500.00");
        assert_eq!(
            l.amount_title.as_deref(),
            Some("Estimated from the 3-payment average")
        );
        s.category_path = None;
        s.amount = None;
        let l = labels(&row(&s), "Everyday Checking", &accounts);
        assert_eq!(l.who, "Everyday Checking");
        assert_eq!(l.amount, "from history");
    }

    #[test]
    fn signs_flip_without_floats() {
        assert_eq!(negate("380.00"), "-380.00");
        assert_eq!(negate("-0.10"), "0.10");
        assert_eq!(negate("-0.00"), "0.00");
        assert_eq!(sign("-0.01"), -1);
        assert_eq!(sign("0.00"), 0);
        assert_eq!(
            path_leaf_label("expenses.dining.coffee_shops"),
            "Coffee shops"
        );
        assert_eq!(
            StatusFilter::Paused.empty_words(),
            "No paused scheduled transactions yet — create one, or run detection and accept what Purser finds."
        );
    }
}
