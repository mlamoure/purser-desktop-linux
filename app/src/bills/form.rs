//! The schedule form's logic, without a window: every field of the web app's
//! `pages/schedules/ScheduleForm.tsx` and its split lines (`ScheduleLines.tsx`), how one field
//! changes another, what blocks saving, and the body `POST /schedules` or
//! `PATCH /schedules/{id}` receives. The sheet in `pages/bills` only draws it.
//!
//! Fields are read and written by key ([`ScheduleForm::get`], [`ScheduleForm::set`]) so the
//! sheet binds inputs and choices generically. Money and numbers are kept as typed.

use super::api::{Account, BankText, MatchPreview, MatchPreviewRow, Schedule};
use super::cadence::{
    Cadence, Picker, build_rrule, cadence_label, carry_rule_extras, param, picker_params,
    rrule_params, with_until,
};
use super::rows::{money, sign};
use crate::kit::values;
use serde_json::{Map, Value, json};

/// One choice list: (value, label).
pub type Options = &'static [(&'static str, &'static str)];

pub const ENDS: Options = &[("never", "Never"), ("on", "On a date")];
pub const DATE_TYPES: Options = &[
    ("fixed", "Known recurring date"),
    ("estimated", "Estimated arrival date"),
];
pub const AMOUNT_TYPES: Options = &[("fixed", "Fixed"), ("estimated", "Estimated from history")];
pub const ESTIMATE_BASES: Options = &[
    ("last", "Last matched amount"),
    ("rolling_avg_3", "Average of last 3"),
    ("rolling_avg_12", "Average of last 12"),
];
/// Offered only for a transfer.
pub const COUNTERPARTY_BASIS: (&str, &str) =
    ("counterparty_balance", "Pay the other account's balance");
/// A card payment of what is owed so far (purser#1675), and later payments with no estimate.
pub const CYCLE_TO_DATE: &str = "cycle_to_date";
pub const NO_ESTIMATE: &str = "none";
pub const PAYMENT_AMOUNTS: Options = &[
    ("", "By the amount settings"),
    ("statement_balance", "Statement balance"),
    (CYCLE_TO_DATE, "Spending so far"),
    ("minimum_due", "Minimum due"),
    ("fixed", "Fixed amount"),
    ("current_balance", "Current balance"),
];
pub const LATER_ESTIMATES: Options = &[
    ("statement_average", "Average of past statements"),
    ("same_cycle_last_year", "Same statement last year"),
    ("fixed", "Fixed amount"),
    (NO_ESTIMATE, "No estimate"),
];
pub const AMOUNT_MATCHES: Options = &[
    ("exact", "Exactly the amount above"),
    ("within", "The amount above, give or take"),
    ("any", "Any amount"),
];
/// The Bank text criterion's first choice: a bill's, and a transfer's, which has no payee.
pub const LOOKS_LIKE_PAYEE: &str = "Looks like the payee";
pub const NAMES_OTHER_ACCOUNT: &str = "Names the other account";
/// The Date criterion's days either side of the due date.
pub const MATCH_DAYS: Options = &[
    ("0", "0"),
    ("1", "1"),
    ("2", "2"),
    ("3", "3"),
    ("4", "4"),
    ("5", "5"),
];
/// The most bank texts a schedule holds, and the fewest letters or digits one needs to be looked
/// for inside a longer word (the server's limits).
pub const TEXTS_MAX: usize = 10;
pub const TEXTS_FULL: &str = "A scheduled transaction looks for at most 10 texts.";
pub const ANYWHERE_MIN: usize = 4;
pub const ON_DIFFERENCE: Options = &[
    ("line", "Add it to a line"),
    ("category", "Put it in its own category"),
    ("ask", "Ask me"),
];

pub const WHAT_IT_IS: (&str, &str) = ("What it is", "The account, what it is called and how much.");
/// The same line when the form pays a credit card.
pub const CARD_PAYMENT: &str = "A payment from one of your accounts to a credit card.";
pub const WHEN: &str = "When it happens";
pub const HOW_MATCHED: (&str, &str) = (
    "How Purser matches it to a transaction",
    "A bank transaction is matched to this on its own only when all three agree.",
);
pub const PAYEE_HELP: &str = "What the transaction is called once it is matched.";
pub const PREVIEW_TITLE: &str = "Recent bank transactions on this account";
pub const ENDS_HELP: &str = "An occurrence on this day still happens; none after it.";
/// Every 2 weeks only: the start decides which of the two weeks.
pub const START_HELP: &str = "Every 2 weeks counts from here; use the last real occurrence.";
pub const SPLIT_HELP: &str = "When the bank transaction is matched, it is split into these lines.";
pub const LOAN_HELP: &str = "Mark the loan account and its interest category. Their amounts set the payment toward the loan. Purser calculates the split when the occurrence enters.";
pub const LINE_DIFFERENCE_HELP: &str = "The largest category line in the transaction's direction takes the difference when you leave every line unmarked.";
pub const ASK_DIFFERENCE_HELP: &str = "Nothing is split on its own when the amount differs: you get a card with these lines and the difference, to accept or edit.";

/// A stored amount for editing: "5.0000" → "5.00".
pub fn edit_text(stored: &str) -> String {
    let s = stored.trim();
    let (int, frac) = s.split_once('.').unwrap_or((s, ""));
    let int_ok = {
        let d = int.strip_prefix('-').unwrap_or(int);
        !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit())
    };
    if !int_ok || !frac.bytes().all(|b| b.is_ascii_digit()) {
        return stored.to_string();
    }
    let mut places = frac.trim_end_matches('0').to_string();
    while places.len() < 2 {
        places.push('0');
    }
    format!("{int}.{places}")
}

/// A typed amount in ten-thousandths (exact integer arithmetic, never a float); `None` when it
/// is not an amount.
pub fn to_units(value: &str) -> Option<i128> {
    let v = value.trim();
    let (neg, rest) = match v.as_bytes().first() {
        Some(b'-') => (true, &v[1..]),
        Some(b'+') => (false, &v[1..]),
        _ => (false, v),
    };
    let (int, frac) = match rest.split_once('.') {
        Some((i, f)) => (i, Some(f)),
        None => (rest, None),
    };
    let frac_s = frac.unwrap_or("");
    if (int.is_empty() && frac_s.is_empty())
        || frac_s.len() > 4
        || !int.bytes().all(|b| b.is_ascii_digit())
        || !frac_s.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let i: i128 = if int.is_empty() { 0 } else { int.parse().ok()? };
    let f: i128 = format!("{frac_s:0<4}").parse().ok()?;
    let u = i.checked_mul(10_000)?.checked_add(f)?;
    Some(if neg { -u } else { u })
}

/// Ten-thousandths back to a decimal string, cents unless finer.
pub fn from_units(units: i128) -> String {
    let neg = units < 0;
    let a = units.abs();
    let frac = format!("{:04}", a % 10_000);
    let shown = if frac.ends_with("00") {
        &frac[..2]
    } else {
        &frac[..]
    };
    format!("{}{}.{shown}", if neg { "-" } else { "" }, a / 10_000)
}

/// One split line as the form holds it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LineDraft {
    /// A category path or `[account path]`.
    pub category: String,
    pub amount: String,
    pub memo: String,
    pub takes_difference: bool,
    pub from_loan_terms: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Lines {
    pub lines: Vec<LineDraft>,
    /// `line`, `category` or `ask`.
    pub on_difference: String,
    /// line: a line's target ("" = the largest line); category: a category path.
    pub difference_target: String,
}

impl Lines {
    /// Lines that can be sent: none, or two or more each with a target and a non-zero amount.
    pub fn problem(&self) -> Option<&'static str> {
        if self.lines.is_empty() {
            return None;
        }
        if self.lines.len() < 2 {
            return Some("A split needs two or more lines.");
        }
        if self
            .lines
            .iter()
            .any(|l| l.category.is_empty() || to_units(&l.amount).unwrap_or(0) == 0)
        {
            return Some("Each line needs a category or account and an amount.");
        }
        let marked: Vec<&LineDraft> = self.lines.iter().filter(|l| l.from_loan_terms).collect();
        if !marked.is_empty()
            && (marked.len() != 2
                || marked
                    .iter()
                    .filter(|l| l.category.starts_with('['))
                    .count()
                    != 1)
        {
            return Some("Mark the loan account and its interest category.");
        }
        if self.on_difference == "category" && self.difference_target.is_empty() {
            return Some("Choose the category the difference goes to.");
        }
        None
    }

    pub fn body(&self) -> Map<String, Value> {
        let lines: Vec<Value> = self
            .lines
            .iter()
            .map(|l| {
                let mut o = Map::new();
                o.insert("category".into(), json!(l.category));
                o.insert("amount".into(), json!(l.amount.trim()));
                let memo = l.memo.trim();
                o.insert(
                    "memo".into(),
                    if memo.is_empty() {
                        Value::Null
                    } else {
                        json!(memo)
                    },
                );
                if l.takes_difference && self.on_difference == "line" {
                    o.insert("takes_difference".into(), json!(true));
                }
                if l.from_loan_terms {
                    o.insert("from_loan_terms".into(), json!(true));
                }
                Value::Object(o)
            })
            .collect();
        let mut m = Map::new();
        m.insert("lines".into(), Value::Array(lines));
        m.insert("on_difference".into(), json!(self.on_difference));
        m.insert(
            "difference_target".into(),
            if self.on_difference == "ask" || self.difference_target.is_empty() {
                Value::Null
            } else {
                json!(self.difference_target)
            },
        );
        m
    }

    /// Replace the lines, keeping the difference target only while a line still names it.
    pub fn set_lines(&mut self, next: Vec<LineDraft>) {
        let keep = self.on_difference != "line"
            || next.iter().any(|l| l.category == self.difference_target);
        if !keep {
            self.difference_target.clear();
        }
        self.lines = next;
    }

    /// Mark line `i` as the one that takes any difference (only one can).
    pub fn mark_difference(&mut self, i: usize, checked: bool) {
        for (j, l) in self.lines.iter_mut().enumerate() {
            l.takes_difference = j == i && checked;
        }
        self.difference_target.clear();
    }

    pub fn set_on_difference(&mut self, v: &str) {
        self.on_difference = v.to_string();
        self.difference_target.clear();
    }

    /// "The lines add up to $90.00; the schedule expects $95.00."
    pub fn total_words(&self, amount: &str, estimated: bool) -> String {
        let sum: i128 = self
            .lines
            .iter()
            .map(|l| to_units(&l.amount).unwrap_or(0))
            .fold(0, i128::saturating_add);
        let mut s = format!("The lines add up to {}", money(Some(&from_units(sum))));
        match to_units(amount) {
            Some(e) if e != sum => s.push_str(&format!(
                "; the schedule expects {}{}.",
                if estimated { "about " } else { "" },
                money(Some(&from_units(e)))
            )),
            _ => s.push('.'),
        }
        s
    }
}

/// The form.
#[derive(Clone, Debug)]
pub struct ScheduleForm {
    pub existing: Option<Schedule>,
    /// What `existing` is called where it is listed ([`super::rows::Labels::who`]), never its
    /// stored name: that is the memo when the schedule has one (purser#1609).
    pub name: String,
    f: Map<String, Value>,
    pub lines: Lines,
    original_lines: Lines,
    /// The rule and end the form opened with: an edit sends a rule only when the cadence
    /// changed, and an end only when it changed.
    opened: (String, Option<String>),
    /// The texts of "Contains any of", blank ones included while they are typed.
    pub texts: Vec<BankText>,
    /// The Bank text criterion the form opened with: an edit sends it only when it changed.
    opened_rule: (String, Vec<BankText>),
    /// The split is open.
    pub lines_open: bool,
    today: String,
}

const TEXT_KEYS: [&str; 27] = [
    "payee",
    "memo",
    "account",
    "target",
    "cadence",
    "weekday",
    "day",
    "day2",
    "month",
    "custom",
    "dtstart",
    "ends",
    "ends_on",
    "date_type",
    "auto_enter",
    "amount_type",
    "estimate_basis",
    "amount",
    "amount_match",
    "within_amount",
    "within_percent",
    "match_days",
    "payee_match",
    "exact_text",
    "payment_amount",
    "later_estimate",
    "later_window",
];

fn num(s: &str, default: i64) -> i64 {
    s.trim().parse().unwrap_or(default)
}

impl ScheduleForm {
    /// A new form (`existing` None) on `account_path`, or an edit of `existing`.
    pub fn new(
        accounts: &[Account],
        existing: Option<&Schedule>,
        account_path: Option<&str>,
        today: &str,
    ) -> Self {
        let p = existing.map(|e| rrule_params(&e.rrule)).unwrap_or_default();
        let bymonthday: Vec<i64> = param(&p, "BYMONTHDAY")
            .map(|d| d.split(',').map(|x| num(x, 0)).collect())
            .unwrap_or_default();
        let interval = num(param(&p, "INTERVAL").unwrap_or("1"), 1);
        let mut cadence = Cadence::Monthly;
        if existing.is_some() {
            cadence = match param(&p, "FREQ") {
                Some("WEEKLY") if interval == 2 => Cadence::Biweekly,
                Some("WEEKLY") => Cadence::Weekly,
                Some("MONTHLY") if interval == 3 => Cadence::Quarterly,
                Some("MONTHLY") if bymonthday.len() == 2 => Cadence::Semimonthly,
                Some("MONTHLY") if interval == 1 => Cadence::Monthly,
                Some("YEARLY") => Cadence::Yearly,
                _ => Cadence::Custom,
            };
        }
        let picker = Picker {
            cadence,
            weekday: param(&p, "BYDAY").unwrap_or("FR").to_string(),
            day: bymonthday
                .first()
                .copied()
                .unwrap_or_else(|| num(&today[8..10], 1)),
            day2: bymonthday.get(1).copied().unwrap_or(20),
            month: num(param(&p, "BYMONTH").unwrap_or(&today[5..7]), 1),
            custom: existing.map(|e| e.rrule.clone()).unwrap_or_default(),
        };
        // The picker shows a rule only when it writes exactly that rule (its end aside); any
        // other shape is a custom rule, kept as written.
        if let Some(e) = existing
            && cadence != Cadence::Custom
        {
            let mut built = rrule_params(&build_rrule(&picker));
            let mut own = picker_params(&e.rrule);
            built.sort();
            own.sort();
            if built != own {
                cadence = Cadence::Custom;
            }
        }
        if existing.is_some_and(|e| e.once) {
            cadence = Cadence::Once;
        }
        let counterparty = existing
            .and_then(|e| e.counterparty_account_id.as_deref())
            .and_then(|id| accounts.iter().find(|a| a.id == id))
            .map(|a| a.path.clone());
        let account = account_path.map(String::from).unwrap_or_else(|| {
            accounts
                .iter()
                .find(|a| !a.is_virtual && a.closed_at.is_none())
                .map(|a| a.path.clone())
                .unwrap_or_default()
        });
        let s = |v: Option<&String>| v.cloned().unwrap_or_default();
        let mut f = Map::new();
        let mut put = |k: &str, v: String| {
            f.insert(k.into(), Value::String(v));
        };
        put("payee", s(existing.and_then(|e| e.payee.as_ref())));
        put("memo", s(existing.and_then(|e| e.memo.as_ref())));
        put("account", account);
        put(
            "target",
            match counterparty {
                Some(c) => format!("[{c}]"),
                None => s(existing.and_then(|e| e.category_path.as_ref())),
            },
        );
        put("cadence", cadence.key().into());
        put("weekday", picker.weekday.clone());
        put("day", picker.day.to_string());
        put("day2", picker.day2.to_string());
        put("month", picker.month.to_string());
        put("custom", picker.custom.clone());
        put(
            "dtstart",
            existing
                .map(|e| e.dtstart.clone())
                .unwrap_or_else(|| today.to_string()),
        );
        let ends_on = existing.and_then(|e| e.ends_on.clone());
        put(
            "ends",
            if ends_on.is_some() { "on" } else { "never" }.into(),
        );
        put("ends_on", ends_on.unwrap_or_default());
        put(
            "date_type",
            existing
                .map(|e| e.date_type.clone())
                .unwrap_or_else(|| "fixed".into()),
        );
        put(
            "auto_enter",
            (existing.map(|e| e.autopost_policy.as_str()) != Some("wait_for_match")).to_string(),
        );
        put(
            "amount_type",
            existing
                .map(|e| e.amount_type.clone())
                .unwrap_or_else(|| "fixed".into()),
        );
        put(
            "estimate_basis",
            existing
                .and_then(|e| e.estimate_basis.clone())
                .unwrap_or_else(|| "rolling_avg_3".into()),
        );
        put(
            "amount",
            existing
                .and_then(|e| e.amount.as_deref())
                .map(edit_text)
                .unwrap_or_default(),
        );
        put(
            "amount_match",
            existing
                .map(|e| e.amount_match.clone())
                .unwrap_or_else(|| "exact".into()),
        );
        put(
            "within_amount",
            existing
                .and_then(|e| e.within_amount.as_deref())
                .map(edit_text)
                .unwrap_or_default(),
        );
        put(
            "within_percent",
            s(existing.and_then(|e| e.within_percent.as_ref())),
        );
        put(
            "match_days",
            existing.and_then(|e| e.match_days).unwrap_or(3).to_string(),
        );
        put(
            "payee_match",
            existing
                .and_then(|e| e.payee_match.clone())
                .unwrap_or_else(|| "automatic".into()),
        );
        let stored = existing
            .map(|e| e.payee_match_texts.clone())
            .unwrap_or_default();
        let exact = existing.is_some_and(|e| e.payee_match.as_deref() == Some("equals"));
        put(
            "exact_text",
            if exact {
                stored.first().map(|t| t.text.clone()).unwrap_or_default()
            } else {
                String::new()
            },
        );
        put(
            "payment_amount",
            s(existing.and_then(|e| e.payment_amount.as_ref())),
        );
        put(
            "later_estimate",
            existing
                .and_then(|e| e.later_estimate.clone())
                .unwrap_or_else(|| "statement_average".into()),
        );
        put(
            "later_window",
            existing
                .and_then(|e| e.later_window)
                .unwrap_or(6)
                .to_string(),
        );

        let all = existing.map(|e| e.lines.clone()).unwrap_or_default();
        let lines = Lines {
            lines: all
                .iter()
                .enumerate()
                .map(|(index, l)| {
                    let cat = l.category.clone().unwrap_or_default();
                    let e = existing.expect("lines come from an existing schedule");
                    let target = e.difference_target.as_deref();
                    let implicit = e.on_difference.as_deref().unwrap_or("line") == "line"
                        && target.is_some()
                        && !cat.starts_with('[')
                        && !all.iter().any(|i| i.takes_difference)
                        && Some(index) == all.iter().position(|i| i.category.as_deref() == target);
                    LineDraft {
                        category: cat,
                        amount: edit_text(&l.amount),
                        memo: l.memo.clone().unwrap_or_default(),
                        takes_difference: l.takes_difference || implicit,
                        from_loan_terms: l.from_loan_terms,
                    }
                })
                .collect(),
            on_difference: existing
                .and_then(|e| e.on_difference.clone())
                .unwrap_or_else(|| "line".into()),
            difference_target: existing
                .and_then(|e| e.difference_target.clone())
                .unwrap_or_default(),
        };
        let mut form = ScheduleForm {
            existing: existing.cloned(),
            name: "scheduled transaction".into(),
            f,
            original_lines: lines.clone(),
            lines_open: !lines.lines.is_empty(),
            lines,
            opened: (String::new(), None),
            texts: if exact { Vec::new() } else { stored },
            opened_rule: (String::new(), Vec::new()),
            today: today.to_string(),
        };
        form.opened_rule = form.bank_text_rule();
        form.opened = (form.rrule(), form.ends_on());
        form
    }

    /// A field's value as typed ("true"/"false" for the checkbox).
    pub fn get(&self, key: &str) -> String {
        self.f
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    }

    pub fn is_key(key: &str) -> bool {
        TEXT_KEYS.contains(&key)
    }

    /// Set a field, with the web form's knock-on changes: switching the amount's kind proposes
    /// the new kind's match option; making an existing schedule one-time moves it to its next
    /// due date; "Contains any of" starts with a text to type; a card payment of the spending so
    /// far leaves later payments without an estimate, and any other brings the average back.
    pub fn set(&mut self, key: &str, value: &str) {
        let kind_before = self.amount_kind();
        let was = self.cadence();
        let payment_before = self.get("payment_amount");
        self.f.insert(key.into(), Value::String(value.to_string()));
        if (key == "amount_type" || key == "payment_amount") && self.amount_kind() != kind_before {
            let m = if self.amount_kind() == "fixed" {
                "exact"
            } else {
                "any"
            };
            self.f.insert("amount_match".into(), json!(m));
        }
        if key == "payment_amount" && value != payment_before {
            if value == CYCLE_TO_DATE {
                self.f.insert("later_estimate".into(), json!(NO_ESTIMATE));
            } else if self.get("later_estimate") == NO_ESTIMATE {
                self.f
                    .insert("later_estimate".into(), json!("statement_average"));
            }
        }
        if key == "payee_match" && value == "contains" && self.texts.is_empty() {
            self.texts.push(BankText::default());
        }
        if key == "cadence"
            && value == "once"
            && was != Cadence::Once
            && let Some(e) = &self.existing
            && !e.once
        {
            let d = e.next_due.clone().unwrap_or_else(|| self.today.clone());
            self.f.insert("dtstart".into(), json!(d));
        }
    }

    /// Fixed or estimated: a card payment sized from its statement is estimated.
    pub fn amount_kind(&self) -> &'static str {
        let pa = self.get("payment_amount");
        if !pa.is_empty() && pa != "fixed" {
            return "estimated";
        }
        if self.get("amount_type") == "estimated" {
            "estimated"
        } else {
            "fixed"
        }
    }

    /// Later payments are estimated from statements: how many to average is asked.
    pub fn averages_statements(&self) -> bool {
        !matches!(self.get("later_estimate").as_str(), "fixed" | NO_ESTIMATE)
    }

    pub fn cadence(&self) -> Cadence {
        Cadence::from_key(&self.get("cadence")).unwrap_or(Cadence::Monthly)
    }

    pub fn once(&self) -> bool {
        self.cadence() == Cadence::Once
    }

    pub fn rrule(&self) -> String {
        build_rrule(&Picker {
            cadence: self.cadence(),
            weekday: self.get("weekday"),
            day: num(&self.get("day"), 1),
            day2: num(&self.get("day2"), 1),
            month: num(&self.get("month"), 1),
            custom: self.get("custom"),
        })
    }

    pub fn ends_on(&self) -> Option<String> {
        (!self.once() && self.get("ends") == "on").then(|| self.get("ends_on"))
    }

    pub fn is_transfer(&self) -> bool {
        self.get("target").starts_with('[')
    }

    /// The credit card a transfer pays, when it pays one (Card payment, Later payments).
    pub fn card<'a>(&self, accounts: &'a [Account]) -> Option<&'a Account> {
        if !self.is_transfer() {
            return None;
        }
        let t = self.get("target");
        let path = &t[1..t.len() - 1];
        accounts
            .iter()
            .find(|a| a.path == path && a.account_type == "credit_card")
    }

    /// The money direction for the category choice's transfer words.
    pub fn credit(&self) -> bool {
        sign(&self.get("amount")) > 0
    }

    pub fn needs_payee(&self) -> bool {
        !self.is_transfer()
            && self.get("payee").trim().is_empty()
            && self.get("memo").trim().is_empty()
    }
    pub fn needs_end(&self) -> bool {
        self.get("ends") == "on" && !self.once() && self.get("ends_on").is_empty()
    }
    pub fn needs_tolerance(&self) -> bool {
        self.get("amount_match") == "within"
            && self.get("within_amount").trim().is_empty()
            && self.get("within_percent").trim().is_empty()
    }
    /// The Bank text criterion as the server takes it: the mode, and its texts without the
    /// blank ones.
    pub fn bank_text_rule(&self) -> (String, Vec<BankText>) {
        let mode = self.get("payee_match");
        let texts = match mode.as_str() {
            "contains" => self
                .texts
                .iter()
                .filter(|t| t.size() > 0)
                .map(|t| BankText {
                    text: t.text.trim().to_string(),
                    anywhere: t.anywhere,
                })
                .collect(),
            "equals" => {
                let t = BankText {
                    text: self.get("exact_text").trim().to_string(),
                    anywhere: false,
                };
                if t.size() > 0 { vec![t] } else { Vec::new() }
            }
            _ => Vec::new(),
        };
        (mode, texts)
    }

    fn rule_changed(&self) -> bool {
        self.bank_text_rule() != self.opened_rule
    }

    /// A rule with no text yet. A rule left as it was opened is not asked about: a server that
    /// does not send the texts keeps its own.
    pub fn needs_bank_text(&self) -> bool {
        let (mode, texts) = self.bank_text_rule();
        mode != "automatic" && texts.is_empty() && (self.rule_changed() || self.existing.is_none())
    }

    /// A text to look for inside longer words that is too short for it.
    pub fn short_bank_text(&self) -> bool {
        let (_, texts) = self.bank_text_rule();
        texts.iter().any(|t| t.anywhere && t.size() < ANYWHERE_MIN)
    }

    /// What the bank's text is compared with by "Looks like the payee": the payee, or the memo
    /// of a bill without one. A transfer's payee is the stored one (the form has no field for
    /// it); most have none, and then the server says what is looked for.
    pub fn looks_like(&self) -> Option<String> {
        let words = if self.is_transfer() {
            self.existing.as_ref().and_then(|e| e.payee.clone())
        } else {
            [self.get("payee"), self.get("memo")]
                .into_iter()
                .find(|v| !v.trim().is_empty())
        };
        words
            .map(|w| w.trim().to_string())
            .filter(|w| !w.is_empty())
    }

    /// The Bank text choices: a transfer without a payee is found by its other account.
    pub fn bank_text_options(&self) -> [(&'static str, &'static str); 3] {
        let first = if self.is_transfer() && self.looks_like().is_none() {
            NAMES_OTHER_ACCOUNT
        } else {
            LOOKS_LIKE_PAYEE
        };
        [
            ("automatic", first),
            ("contains", "Contains any of"),
            ("equals", "Is exactly"),
        ]
    }

    /// The reasons Save is off, in the form's order; the footer says the first.
    pub fn problems(&self) -> Vec<String> {
        let mut p: Vec<String> = Vec::new();
        if self.needs_payee() {
            p.push("Enter a payee (or a memo) to save.".into());
        }
        if !self.is_transfer() && self.lines.problem().is_some() {
            p.push("Finish the split to save.".into());
        }
        if self.rrule().is_empty() {
            p.push("Enter the repeat rule to save.".into());
        }
        if self.once() && self.get("dtstart").is_empty() {
            p.push("Enter the date to save.".into());
        }
        if self.needs_end() {
            p.push("Enter the last date to save.".into());
        }
        if self.needs_tolerance() {
            p.push("Enter an amount or a percent to save.".into());
        }
        if self.needs_bank_text() {
            p.push(format!(
                "Enter a bank text to save, or choose {}.",
                self.bank_text_options()[0].1
            ));
        }
        if self.short_bank_text() {
            p.push(
                "A text looked for inside a longer word needs at least four letters or digits."
                    .into(),
            );
        }
        p
    }

    /// The Amount criterion's result, as the server works it out from the amount above: the
    /// words, and the figures after them, in the account's currency. None while there is no
    /// answer yet.
    pub fn amount_words(
        &self,
        preview: Option<&MatchPreview>,
        currency: &str,
    ) -> Option<(String, String)> {
        let money = |v: &str| values::money(Some(v), currency);
        if self.get("amount_match") == "any" {
            return Some(("The amount above is not compared.".into(), String::new()));
        }
        let p = preview?;
        let estimated = self.amount_kind() == "estimated";
        let (Some(low), Some(high)) = (&p.amount_low, &p.amount_high) else {
            let why = if estimated {
                "There is no estimate yet, so the amount is not compared."
            } else {
                "Enter the amount above."
            };
            return p
                .expected_amount
                .is_none()
                .then(|| (why.into(), String::new()));
        };
        Some(if to_units(low) == to_units(high) {
            let lead = if estimated {
                "Matches the estimate only, now"
            } else {
                "Matches only"
            };
            (lead.into(), money(low))
        } else {
            let lead = if estimated {
                "Around the estimate, now"
            } else {
                "Matches"
            };
            (lead.into(), format!("{} to {}", money(low), money(high)))
        })
    }

    /// The body `POST /schedules/match-preview` takes: the form as it stands. An amount, a
    /// percent or a window still being typed is left out rather than refused. None while the
    /// repeat rule or a one-time day is missing.
    pub fn preview_body(&self, accounts: &[Account]) -> Option<Value> {
        let rrule = self.rrule();
        let dtstart = self.get("dtstart");
        let account = self.get("account");
        if account.is_empty() || rrule.is_empty() || (self.once() && dtstart.is_empty()) {
            return None;
        }
        let mut b = Map::new();
        b.insert("account".into(), json!(account));
        if let Some(e) = &self.existing {
            b.insert("schedule_id".into(), json!(e.id));
        }
        if self.once() {
            b.insert("once".into(), json!(true));
        } else {
            // The rule as saving would leave it: the stored one or the one an edit writes, with
            // the end the form shows.
            let rule = match &self.existing {
                Some(e) if rrule == self.opened.0 => e.rrule.clone(),
                Some(e) => self.edited_rule(&rrule, e),
                None => rrule,
            };
            let end = self.ends_on().filter(|d| !d.is_empty());
            b.insert("rrule".into(), json!(with_until(&rule, end.as_deref())));
        }
        if !dtstart.is_empty() {
            b.insert("dtstart".into(), json!(dtstart));
        }
        let transfer = self.is_transfer();
        if transfer {
            let target = self.get("target");
            b.insert(
                "counterparty_account".into(),
                json!(&target[1..target.len() - 1]),
            );
            if let Some(p) = self.looks_like() {
                b.insert("payee".into(), json!(p));
            }
        } else {
            for k in ["payee", "memo"] {
                let v = self.get(k);
                if !v.trim().is_empty() {
                    b.insert(k.into(), json!(v.trim()));
                }
            }
        }
        let amount_type = self.get("amount_type");
        b.insert("amount_type".into(), json!(amount_type));
        if amount_type == "estimated" {
            b.insert("estimate_basis".into(), json!(self.get("estimate_basis")));
        }
        let amount = self.get("amount");
        if let Some(u) = to_units(&amount) {
            b.insert("amount".into(), json!(from_units(u)));
        }
        let payment = self.get("payment_amount");
        if self.card(accounts).is_some() && !payment.is_empty() {
            b.insert("payment_amount".into(), json!(payment));
            let later = self.get("later_estimate");
            if later != NO_ESTIMATE {
                b.insert(
                    "later_window".into(),
                    json!(num(&self.get("later_window"), 6).clamp(1, 24)),
                );
            }
            b.insert("later_estimate".into(), json!(later));
        }
        let option = self.get("amount_match");
        if option == "within" {
            let within = self.get("within_amount");
            if let Some(u) = to_units(&within).filter(|u| *u >= 0) {
                b.insert("within_amount".into(), json!(from_units(u)));
            }
            // Over 0 and at most 100, two decimals.
            let percent = self.get("within_percent");
            if let Some(u) =
                to_units(&percent).filter(|u| *u > 0 && *u <= 1_000_000 && u % 100 == 0)
            {
                b.insert("within_percent".into(), json!(from_units(u)));
            }
        }
        b.insert("amount_match".into(), json!(option));
        b.insert(
            "match_days".into(),
            json!(num(&self.get("match_days"), 3).clamp(0, 5)),
        );
        let (mode, texts) = self.bank_text_rule();
        b.insert("payee_match".into(), json!(mode));
        b.insert("payee_match_texts".into(), json!(texts));
        Some(Value::Object(b))
    }

    /// The rule an edit writes when the cadence changed: a custom rule as typed; a picked cadence
    /// keeps the end and the extra dates the picker does not edit.
    fn edited_rule(&self, rrule: &str, existing: &Schedule) -> String {
        if self.cadence() == Cadence::Custom {
            rrule.to_string()
        } else {
            carry_rule_extras(rrule, &existing.rrule)
        }
    }

    pub fn can_save(&self) -> bool {
        self.problems().is_empty()
    }

    /// "Repeats monthly on the 15" / "Happens once on Jan 2, 2027".
    pub fn summary(&self) -> String {
        let r = self.rrule();
        if r.is_empty() {
            return "Repeats by the rule you write.".into();
        }
        let rule = match self.ends_on() {
            Some(e) if !e.is_empty() => with_until(&r, Some(&e)),
            _ => r,
        };
        let start = self.get("dtstart");
        let words = cadence_label(&rule, (!start.is_empty()).then_some(start.as_str()));
        format!(
            "{} {words}",
            if self.once() { "Happens" } else { "Repeats" }
        )
    }

    pub fn title(&self) -> String {
        match &self.existing {
            Some(_) => format!("Edit {}", self.name),
            None => "New scheduled transaction".into(),
        }
    }

    /// The request that saves the form: (method, path, body).
    pub fn request(&self, accounts: &[Account]) -> (&'static str, String, Value) {
        let transfer = self.is_transfer();
        let target = self.get("target");
        let rrule = self.rrule();
        let ends_on = self.ends_on();
        let mut b = Map::new();
        // A one-time schedule is `once: true`. On an edit the rule goes only when the cadence
        // changed: a custom rule as typed; a picked cadence keeps the end and the extra dates
        // the picker does not edit. The end goes when it changed, as `ends_on`.
        match (&self.existing, self.once()) {
            (Some(e), true) if e.once => {}
            (_, true) => {
                b.insert("once".into(), json!(true));
            }
            (None, false) => {
                b.insert("rrule".into(), json!(rrule));
                b.insert("ends_on".into(), json!(ends_on));
            }
            (Some(e), false) => {
                if rrule != self.opened.0 {
                    b.insert("rrule".into(), json!(self.edited_rule(&rrule, e)));
                }
                if ends_on != self.opened.1 {
                    b.insert("ends_on".into(), json!(ends_on));
                }
            }
        }
        let dtstart = self.get("dtstart");
        b.insert(
            "dtstart".into(),
            if dtstart.is_empty() {
                Value::Null
            } else {
                json!(dtstart)
            },
        );
        b.insert("date_type".into(), json!(self.get("date_type")));
        b.insert(
            "autopost_policy".into(),
            json!(if self.get("auto_enter") == "true" {
                "auto_post"
            } else {
                "wait_for_match"
            }),
        );
        let amount_type = self.get("amount_type");
        b.insert("amount_type".into(), json!(amount_type));
        let amount = self.get("amount");
        b.insert(
            "amount".into(),
            if amount.is_empty() {
                Value::Null
            } else {
                json!(amount)
            },
        );
        b.insert(
            "category".into(),
            if transfer || target.is_empty() {
                Value::Null
            } else {
                json!(target)
            },
        );
        b.insert(
            "counterparty_account".into(),
            if transfer {
                json!(&target[1..target.len() - 1])
            } else {
                Value::Null
            },
        );
        b.insert(
            "estimate_basis".into(),
            if amount_type == "estimated" {
                json!(self.get("estimate_basis"))
            } else {
                Value::Null
            },
        );
        let within = self.get("amount_match") == "within";
        b.insert("amount_match".into(), json!(self.get("amount_match")));
        for k in ["within_amount", "within_percent"] {
            let v = self.get(k);
            b.insert(
                k.into(),
                if within && !v.trim().is_empty() {
                    json!(v.trim())
                } else {
                    Value::Null
                },
            );
        }
        b.insert("match_days".into(), json!(num(&self.get("match_days"), 0)));
        // The Bank text criterion goes when it changed: a new schedule looks like its payee
        // unless it says otherwise.
        if self.rule_changed()
            || (self.existing.is_none() && self.get("payee_match") != "automatic")
        {
            let (mode, texts) = self.bank_text_rule();
            b.insert("payee_match".into(), json!(mode));
            b.insert("payee_match_texts".into(), json!(texts));
        }
        // An unrelated edit keeps the lines already saved on the schedule.
        if !transfer && !(self.existing.is_some() && self.lines == self.original_lines) {
            b.extend(self.lines.body());
        }
        // Statement-cycle sizing only on a payment to a card; all three null turns it off.
        if self.card(accounts).is_some() {
            let pa = self.get("payment_amount");
            if !pa.is_empty() {
                b.insert("payment_amount".into(), json!(pa));
                let later = self.get("later_estimate");
                if later != NO_ESTIMATE {
                    b.insert(
                        "later_window".into(),
                        json!(num(&self.get("later_window"), 6)),
                    );
                }
                b.insert("later_estimate".into(), json!(later));
            } else if self
                .existing
                .as_ref()
                .is_some_and(|e| e.payment_amount.is_some())
            {
                for k in ["payment_amount", "later_estimate", "later_window"] {
                    b.insert(k.into(), Value::Null);
                }
            }
        }
        let payee = self.get("payee").trim().to_string();
        let memo = self.get("memo").trim().to_string();
        match &self.existing {
            Some(e) => {
                // "" clears a payee or memo on the server; a transfer's payee is not ours.
                b.insert(
                    "payee".into(),
                    if transfer { Value::Null } else { json!(payee) },
                );
                b.insert("memo".into(), json!(memo));
                ("PATCH", format!("/schedules/{}", e.id), Value::Object(b))
            }
            None => {
                b.insert("once".into(), json!(self.once()));
                b.insert("account".into(), json!(self.get("account")));
                b.insert(
                    "payee".into(),
                    if transfer || payee.is_empty() {
                        Value::Null
                    } else {
                        json!(payee)
                    },
                );
                b.insert(
                    "memo".into(),
                    if memo.is_empty() {
                        Value::Null
                    } else {
                        json!(memo)
                    },
                );
                b.insert("propose".into(), json!(false));
                ("POST", "/schedules".into(), Value::Object(b))
            }
        }
    }

    /// Open the split; with no lines yet it starts with two empty ones.
    pub fn open_lines(&mut self) {
        self.lines_open = true;
        if self.lines.lines.is_empty() {
            self.lines
                .set_lines(vec![LineDraft::default(), LineDraft::default()]);
        }
    }
}

/// A preview row's verdict: "matches", or which criteria differ.
pub fn verdict(r: &MatchPreviewRow) -> String {
    let differ: Vec<&str> = [
        (r.bank_text_agrees, "bank text"),
        (r.amount_agrees, "amount"),
        (r.date_agrees, "date"),
    ]
    .into_iter()
    .filter(|(agrees, _)| !agrees)
    .map(|(_, name)| name)
    .collect();
    match differ.as_slice() {
        [] => "matches".into(),
        [one] => format!("{one} differs"),
        [one, two] => format!("{one} and {two} differ"),
        _ => "bank text, amount and date differ".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn accounts() -> Vec<Account> {
        serde_json::from_value(json!([
            {"id": "a", "name": "Everyday Checking", "path": "assets.checking", "type": "checking", "is_virtual": false, "closed_at": null},
            {"id": "c", "name": "Rewards Card", "path": "liabilities.card", "type": "credit_card", "is_virtual": false, "closed_at": null, "statement_close_day": 20}
        ]))
        .unwrap()
    }

    fn existing(rrule: &str) -> Schedule {
        serde_json::from_value(json!({
            "id": "s1", "account_id": "a", "amount": "-15.9900", "amount_match": "exact",
            "amount_type": "fixed", "autopost_policy": "auto_post", "dtstart": "2026-01-03",
            "name": "Streaming", "next_due": "2027-01-03", "rrule": rrule, "status": "active",
            "payee": "Example Streaming", "category_path": "expenses.subscriptions"
        }))
        .unwrap()
    }

    #[test]
    fn a_new_form_posts_every_field() {
        let mut f = ScheduleForm::new(&accounts(), None, None, "2026-12-14");
        assert_eq!(f.get("account"), "assets.checking");
        assert_eq!(f.get("day"), "14");
        assert!(!f.can_save(), "a payee or memo is needed");
        assert_eq!(f.problems(), vec!["Enter a payee (or a memo) to save."]);
        f.set("payee", "Example Gym");
        f.set("amount", "-45.00");
        f.set("target", "expenses.health");
        assert!(f.can_save());
        assert_eq!(f.summary(), "Repeats monthly on the 14");
        let (m, path, b) = f.request(&accounts());
        assert_eq!((m, path.as_str()), ("POST", "/schedules"));
        assert_eq!(b["rrule"], "FREQ=MONTHLY;BYMONTHDAY=14");
        assert_eq!(b["payee"], "Example Gym");
        assert_eq!(b["amount"], "-45.00");
        assert_eq!(b["category"], "expenses.health");
        assert_eq!(b["autopost_policy"], "auto_post");
        assert_eq!(b["propose"], false);
        assert_eq!(b["lines"], json!([]));
        assert_eq!(b["match_days"], 3);
        assert!(
            b.get("payee_match").is_none(),
            "Looks like the payee is the default"
        );
    }

    #[test]
    fn the_bank_text_criterion_is_a_list_sent_when_it_changed() {
        let mut f = ScheduleForm::new(&accounts(), None, None, "2026-12-14");
        f.set("payee", "City Water");
        f.set("amount", "-86.00");
        assert_eq!(f.bank_text_options()[0].1, "Looks like the payee");
        assert_eq!(f.looks_like().as_deref(), Some("City Water"));
        f.set("payee_match", "contains");
        assert_eq!(f.texts.len(), 1, "a text to type");
        assert_eq!(
            f.problems(),
            vec!["Enter a bank text to save, or choose Looks like the payee."]
        );
        f.texts[0].text = " CITY WATER ".into();
        f.texts.push(BankText {
            text: "CTY".into(),
            anywhere: true,
        });
        f.texts.push(BankText::default());
        assert_eq!(
            f.problems(),
            vec!["A text looked for inside a longer word needs at least four letters or digits."]
        );
        f.texts[1].text = "CTYWTR".into();
        assert!(f.can_save(), "a blank text is left out");
        let (_, _, b) = f.request(&accounts());
        assert_eq!(b["payee_match"], "contains");
        assert_eq!(
            b["payee_match_texts"],
            json!([{"text": "CITY WATER", "anywhere": false}, {"text": "CTYWTR", "anywhere": true}])
        );
        assert!(b.get("payee_match_text").is_none());
        // The other choices keep what was typed.
        f.set("payee_match", "equals");
        assert!(f.needs_bank_text());
        f.set("exact_text", "CITY WATER UTIL PMT");
        let (_, _, b) = f.request(&accounts());
        assert_eq!(
            b["payee_match_texts"],
            json!([{"text": "CITY WATER UTIL PMT", "anywhere": false}])
        );
        f.set("payee_match", "contains");
        assert_eq!(f.texts.len(), 3);
    }

    #[test]
    fn an_edit_sends_the_bank_texts_only_when_they_changed() {
        let mut e = existing("FREQ=MONTHLY;BYMONTHDAY=3");
        e.payee_match = Some("contains".into());
        e.payee_match_texts = vec![BankText {
            text: "EXAMPLE STREAM".into(),
            anywhere: false,
        }];
        let mut f = ScheduleForm::new(&accounts(), Some(&e), None, "2026-12-14");
        assert_eq!(f.texts, e.payee_match_texts);
        let (_, _, b) = f.request(&accounts());
        assert!(b.get("payee_match").is_none() && b.get("payee_match_texts").is_none());
        f.set("payee_match", "automatic");
        let (_, _, b) = f.request(&accounts());
        assert_eq!(b["payee_match"], "automatic");
        assert_eq!(b["payee_match_texts"], json!([]));
        // A server that does not send the texts: the rule stays as it is, and the form saves.
        e.payee_match_texts.clear();
        let f = ScheduleForm::new(&accounts(), Some(&e), None, "2026-12-14");
        assert!(f.can_save());
        assert!(f.request(&accounts()).2.get("payee_match").is_none());
    }

    #[test]
    fn a_transfer_is_found_by_its_other_account() {
        let mut f = ScheduleForm::new(&accounts(), None, None, "2026-12-14");
        f.set("payee", "typed before the transfer was chosen");
        f.set("target", "[liabilities.card]");
        assert_eq!(f.bank_text_options()[0].1, "Names the other account");
        let b = f.preview_body(&accounts()).unwrap();
        assert_eq!(b["counterparty_account"], "liabilities.card");
        assert!(b.get("payee").is_none());
        let mut e = existing("FREQ=MONTHLY;BYMONTHDAY=3");
        e.category_path = None;
        e.counterparty_account_id = Some("c".into());
        let f = ScheduleForm::new(&accounts(), Some(&e), None, "2026-12-14");
        assert_eq!(
            f.bank_text_options()[0].1,
            "Looks like the payee",
            "an agent gave this one a payee"
        );
        assert_eq!(
            f.preview_body(&accounts()).unwrap()["payee"],
            "Example Streaming"
        );
    }

    #[test]
    fn the_preview_asks_about_the_form_as_it_stands() {
        let mut e = existing("FREQ=MONTHLY;BYMONTHDAY=3;UNTIL=20271231\nEXDATE:20270203");
        e.ends_on = Some("2027-12-31".into());
        let mut f = ScheduleForm::new(&accounts(), Some(&e), None, "2026-12-14");
        let b = f.preview_body(&accounts()).unwrap();
        assert_eq!(b["schedule_id"], "s1");
        assert_eq!(b["rrule"], e.rrule, "the stored rule while it is unchanged");
        assert_eq!(b["payee_match_texts"], json!([]));
        // Half-typed figures are left out, not refused.
        f.set("amount", "-");
        f.set("amount_match", "within");
        f.set("within_amount", "5.");
        f.set("within_percent", "250");
        let b = f.preview_body(&accounts()).unwrap();
        assert!(b.get("amount").is_none());
        assert_eq!(b["within_amount"], "5.00");
        assert!(b.get("within_percent").is_none());
        f.set("cadence", "custom");
        f.set("custom", "");
        assert!(f.preview_body(&accounts()).is_none(), "no rule yet");
        f.set("cadence", "once");
        let b = f.preview_body(&accounts()).unwrap();
        assert_eq!(b["once"], true);
        assert!(b.get("rrule").is_none());
    }

    /// The preview asks with the rule saving would leave: the end the form shows, and the extra
    /// dates a picked cadence keeps.
    #[test]
    fn the_preview_asks_with_the_rule_as_saved() {
        let mut e = existing("FREQ=MONTHLY;BYMONTHDAY=3;UNTIL=20271231\nEXDATE:20270203");
        e.ends_on = Some("2027-12-31".into());
        let mut f = ScheduleForm::new(&accounts(), Some(&e), None, "2026-12-14");
        let rule = |f: &ScheduleForm| f.preview_body(&accounts()).unwrap()["rrule"].clone();
        assert_eq!(rule(&f), e.rrule);
        f.set("day", "5");
        assert_eq!(
            rule(&f),
            "FREQ=MONTHLY;BYMONTHDAY=5;UNTIL=20271231\nEXDATE:20270203"
        );
        f.set("ends", "never");
        assert_eq!(rule(&f), "FREQ=MONTHLY;BYMONTHDAY=5\nEXDATE:20270203");
        f.set("day", "3");
        assert_eq!(rule(&f), "FREQ=MONTHLY;BYMONTHDAY=3\nEXDATE:20270203");
    }

    #[test]
    fn an_amount_too_long_to_count_is_none() {
        assert_eq!(to_units(&"9".repeat(36)), None);
        assert_eq!(to_units("12.5"), Some(125_000));
    }

    #[test]
    fn the_amounts_result_is_figures() {
        let p = |low: Option<&str>, high: Option<&str>, expected: Option<&str>| MatchPreview {
            amount_low: low.map(Into::into),
            amount_high: high.map(Into::into),
            expected_amount: expected.map(Into::into),
            ..MatchPreview::default()
        };
        let one = p(Some("-86.0000"), Some("-86.0000"), Some("-86.0000"));
        let range = p(Some("-107.50"), Some("-64.50"), Some("-86.00"));
        let mut f = ScheduleForm::new(&accounts(), None, None, "2026-12-14");
        let say = |f: &ScheduleForm, p: &MatchPreview| {
            let (lead, figures) = f.amount_words(Some(p), "USD").unwrap();
            format!("{lead} {figures}").trim().to_string()
        };
        assert_eq!(say(&f, &one), "Matches only -$86.00");
        let figures = |currency| f.amount_words(Some(&one), currency).unwrap().1;
        assert_eq!(figures("EUR"), "-€86.00", "the account's currency");
        assert_eq!(figures("JPY"), "-¥86");
        assert_eq!(say(&f, &p(None, None, None)), "Enter the amount above.");
        assert!(f.amount_words(None, "USD").is_none());
        f.set("amount_match", "within");
        assert_eq!(say(&f, &range), "Matches -$107.50 to -$64.50");
        f.set("amount_type", "estimated");
        assert_eq!(say(&f, &one), "The amount above is not compared.");
        f.set("amount_match", "within");
        assert_eq!(
            say(&f, &range),
            "Around the estimate, now -$107.50 to -$64.50"
        );
        f.set("amount_match", "exact");
        assert_eq!(say(&f, &one), "Matches the estimate only, now -$86.00");
    }

    #[test]
    fn a_verdict_says_which_criteria_differ() {
        let v = |text, amount, date| {
            verdict(&MatchPreviewRow {
                bank_text_agrees: text,
                amount_agrees: amount,
                date_agrees: date,
                ..MatchPreviewRow::default()
            })
        };
        assert_eq!(v(true, true, true), "matches");
        assert_eq!(v(false, true, true), "bank text differs");
        assert_eq!(v(true, false, true), "amount differs");
        assert_eq!(v(true, true, false), "date differs");
        assert_eq!(v(true, false, false), "amount and date differ");
        assert_eq!(v(false, false, true), "bank text and amount differ");
        assert_eq!(v(false, true, false), "bank text and date differ");
        assert_eq!(v(false, false, false), "bank text, amount and date differ");
    }

    #[test]
    fn an_edit_sends_the_rule_only_when_the_cadence_changed() {
        let e = existing("FREQ=MONTHLY;BYMONTHDAY=3;UNTIL=20271231\nEXDATE:20270203");
        let mut f = ScheduleForm::new(&accounts(), Some(&e), None, "2026-12-14");
        assert_eq!(f.cadence(), Cadence::Monthly);
        assert_eq!(f.get("amount"), "-15.99");
        let (m, path, b) = f.request(&accounts());
        assert_eq!((m, path.as_str()), ("PATCH", "/schedules/s1"));
        assert!(b.get("rrule").is_none());
        assert!(b.get("ends_on").is_none());
        assert!(b.get("lines").is_none(), "unchanged lines are not sent");
        f.set("day", "5");
        let (_, _, b) = f.request(&accounts());
        assert_eq!(
            b["rrule"],
            "FREQ=MONTHLY;BYMONTHDAY=5;UNTIL=20271231\nEXDATE:20270203"
        );
        f.set("cadence", "once");
        assert_eq!(
            f.get("dtstart"),
            "2027-01-03",
            "once moves to the next due date"
        );
        let (_, _, b) = f.request(&accounts());
        assert_eq!(b["once"], true);
    }

    #[test]
    fn an_unusual_rule_is_custom_and_kind_switches_propose_a_match() {
        let e = existing("FREQ=WEEKLY;INTERVAL=4;BYDAY=MO");
        let mut f = ScheduleForm::new(&accounts(), Some(&e), None, "2026-12-14");
        assert_eq!(f.cadence(), Cadence::Custom);
        f.set("amount_type", "estimated");
        assert_eq!(f.get("amount_match"), "any");
        f.set("amount_match", "within");
        assert!(f.needs_tolerance());
        f.set("within_percent", "2");
        assert!(f.can_save());
    }

    #[test]
    fn a_card_payment_offers_statement_sizing() {
        let mut f = ScheduleForm::new(&accounts(), None, None, "2026-12-14");
        f.set("target", "[liabilities.card]");
        assert!(f.is_transfer());
        assert!(f.card(&accounts()).is_some());
        assert!(f.can_save(), "a transfer needs no payee");
        f.set("payment_amount", "statement_balance");
        assert_eq!(f.get("amount_match"), "any");
        let (_, _, b) = f.request(&accounts());
        assert_eq!(b["counterparty_account"], "liabilities.card");
        assert_eq!(b["payment_amount"], "statement_balance");
        assert_eq!(b["later_window"], 6);
        assert!(b.get("lines").is_none());
    }

    #[test]
    fn a_card_payment_of_the_spending_so_far_has_no_later_estimate() {
        let mut f = ScheduleForm::new(&accounts(), None, None, "2026-12-14");
        f.set("target", "[liabilities.card]");
        f.set("payment_amount", "cycle_to_date");
        assert_eq!(f.get("later_estimate"), "none");
        assert_eq!(f.get("amount_match"), "any", "an estimated amount");
        assert!(!f.averages_statements());
        let (_, _, b) = f.request(&accounts());
        assert_eq!(b["payment_amount"], "cycle_to_date");
        assert_eq!(b["later_estimate"], "none");
        assert!(b.get("later_window").is_none());
        // The match preview asks about the same payment.
        f.set("amount", "-100.00");
        let asked = f.preview_body(&accounts()).expect("a complete question");
        assert_eq!(asked["payment_amount"], "cycle_to_date");
        assert_eq!(asked["later_estimate"], "none");
        assert!(asked.get("later_window").is_none());
        // Still the person's to change, and choosing the same payment again keeps it.
        f.set("later_estimate", "same_cycle_last_year");
        f.set("payment_amount", "cycle_to_date");
        assert_eq!(f.get("later_estimate"), "same_cycle_last_year");
        assert!(f.averages_statements());
        let (_, _, b) = f.request(&accounts());
        assert_eq!(b["later_window"], 6);
        // Another payment keeps an estimate the person chose, and replaces "No estimate".
        f.set("payment_amount", "minimum_due");
        assert_eq!(f.get("later_estimate"), "same_cycle_last_year");
        f.set("later_estimate", "none");
        f.set("payment_amount", "statement_balance");
        assert_eq!(f.get("later_estimate"), "statement_average");
        f.set("later_estimate", "fixed");
        assert!(!f.averages_statements());
    }

    #[test]
    fn the_new_choices_stand_where_the_web_has_them() {
        assert_eq!(PAYMENT_AMOUNTS[2], ("cycle_to_date", "Spending so far"));
        assert_eq!(LATER_ESTIMATES.last(), Some(&("none", "No estimate")));
    }

    #[test]
    fn lines_need_two_with_amounts_and_add_up_exactly() {
        let mut f = ScheduleForm::new(&accounts(), None, None, "2026-12-14");
        f.set("payee", "Example Utility");
        f.set("amount", "-95.00");
        f.open_lines();
        assert_eq!(f.lines.lines.len(), 2);
        assert_eq!(f.problems(), vec!["Finish the split to save."]);
        f.lines.lines[0] = LineDraft {
            category: "expenses.power".into(),
            amount: "-60.10".into(),
            ..LineDraft::default()
        };
        f.lines.lines[1] = LineDraft {
            category: "expenses.water".into(),
            amount: "-29.90".into(),
            memo: " meter ".into(),
            ..LineDraft::default()
        };
        assert!(f.can_save());
        assert_eq!(
            f.lines.total_words("-95.00", false),
            "The lines add up to -$90.00; the schedule expects -$95.00."
        );
        f.lines.mark_difference(1, true);
        let (_, _, b) = f.request(&accounts());
        assert_eq!(b["lines"][1]["memo"], "meter");
        assert_eq!(b["lines"][1]["takes_difference"], true);
        assert_eq!(b["on_difference"], "line");
        assert_eq!(b["difference_target"], Value::Null);
        assert_eq!(to_units("-0.0001"), Some(-1));
        assert_eq!(to_units("1.23456"), None);
        assert_eq!(from_units(-12_3400), "-12.34");
        assert_eq!(edit_text("5.0000"), "5.00");
    }
}
