//! The schedule form's logic, without a window: every field of the web app's
//! `pages/schedules/ScheduleForm.tsx` and its split lines (`ScheduleLines.tsx`), how one field
//! changes another, what blocks saving, and the body `POST /schedules` or
//! `PATCH /schedules/{id}` receives. The sheet in `pages/bills` only draws it.
//!
//! Fields are read and written by key ([`ScheduleForm::get`], [`ScheduleForm::set`]) so the
//! sheet binds inputs and choices generically. Money and numbers are kept as typed.

use super::api::{Account, Schedule};
use super::cadence::{
    Cadence, Picker, build_rrule, cadence_label, carry_rule_extras, param, picker_params,
    rrule_params, with_until,
};
use super::rows::{money, sign};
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
pub const PAYMENT_AMOUNTS: Options = &[
    ("", "By the amount settings"),
    ("statement_balance", "Statement balance"),
    ("minimum_due", "Minimum due"),
    ("fixed", "Fixed amount"),
    ("current_balance", "Current balance"),
];
pub const LATER_ESTIMATES: Options = &[
    ("statement_average", "Average of past statements"),
    ("same_cycle_last_year", "Same statement last year"),
    ("fixed", "Fixed amount"),
];
pub const AMOUNT_MATCHES: Options = &[
    ("exact", "Exact amount"),
    ("within", "Within an amount or percent"),
    ("any", "Any amount"),
];
pub const PAYEE_MATCHES: Options = &[
    ("automatic", "Automatic"),
    ("equals", "Bank payee equals"),
    ("contains", "Bank payee contains"),
];
pub const ON_DIFFERENCE: Options = &[
    ("line", "Add it to a line"),
    ("category", "Put it in its own category"),
    ("ask", "Ask me"),
];

/// The amount-match words under the amount (web form, verbatim).
pub const AMOUNT_MATCH_HELP: &str = "A bank row from the payee, this close in date and amount, with no other transaction as likely, is a certain match; a different amount the option does not allow waits as a card saying the amount changed. Whether a certain match is confirmed on its own or waits for you is set in Settings. With \"Any amount\", a different charge from the same payee that arrives inside the date window before the real one can settle the bill: for a payee that also sends other amounts (an employer that pays a bonus, a shop you also buy from), choose \"Within an amount or percent\".";
pub const PAYEE_MATCH_HELP: &str = "Automatic compares the bank row's payee with the schedule's. When a rule is set, only bank rows whose payee or description pass it can match this schedule; case, accents and punctuation are ignored. \"Contains\" looks for the text as whole words.";
pub const TRANSFER_HELP: &str =
    "A transfer target makes this a two-account schedule (card payment, contribution).";
pub const ENDS_HELP: &str = "An occurrence on this day still happens; none after it.";
pub const START_HELP: &str = "Every-2-weeks counts from here; use the last real occurrence.";
pub const LINES_HELP: &str = "When an occurrence settles, its bank row is split into these lines. The occurrence itself stays one row in the category above.";
pub const LOAN_HELP: &str = "Mark the loan account and its interest category. Their amounts set the payment toward the loan. Purser calculates the split when the occurrence enters.";
pub const LINE_DIFFERENCE_HELP: &str = "The largest category line in the transaction's direction takes the difference when you leave every line unmarked.";
pub const ASK_DIFFERENCE_HELP: &str = "Nothing is split on its own when the amount differs: the row gets a split card with these lines and the difference, to accept or edit.";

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
    let u = i * 10_000 + f;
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
            .sum();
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
    f: Map<String, Value>,
    pub lines: Lines,
    original_lines: Lines,
    /// The rule and end the form opened with: an edit sends a rule only when the cadence
    /// changed, and an end only when it changed.
    opened: (String, Option<String>),
    /// The Advanced section (the bank payee rule) is open.
    pub advanced: bool,
    /// The Lines section is open.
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
    "payee_match_text",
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
        put("amount", s(existing.and_then(|e| e.amount.as_ref())));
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
        put(
            "payee_match_text",
            s(existing.and_then(|e| e.payee_match_text.as_ref())),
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
            f,
            original_lines: lines.clone(),
            lines_open: !lines.lines.is_empty(),
            lines,
            opened: (String::new(), None),
            advanced: false,
            today: today.to_string(),
        };
        form.advanced = form.get("payee_match") != "automatic";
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
    /// due date.
    pub fn set(&mut self, key: &str, value: &str) {
        let kind_before = self.amount_kind();
        let was = self.cadence();
        self.f.insert(key.into(), Value::String(value.to_string()));
        if (key == "amount_type" || key == "payment_amount") && self.amount_kind() != kind_before {
            let m = if self.amount_kind() == "fixed" {
                "exact"
            } else {
                "any"
            };
            self.f.insert("amount_match".into(), json!(m));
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
    fn amount_kind(&self) -> &'static str {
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
    pub fn payee_rule(&self) -> bool {
        self.get("payee_match") != "automatic"
    }
    pub fn needs_payee_text(&self) -> bool {
        self.payee_rule() && self.get("payee_match_text").trim().is_empty()
    }

    /// The reasons Save is off, in the web form's words (the empty-rule and empty-date cases
    /// have none there either).
    pub fn problems(&self) -> Vec<&'static str> {
        let mut p = Vec::new();
        if self.needs_payee() {
            p.push("Enter a payee (or a memo) to save.");
        }
        if self.needs_tolerance() {
            p.push("Enter an amount or a percent to save.");
        }
        if self.needs_payee_text() {
            p.push("Enter the bank payee text to save, or set the bank's payee back to Automatic.");
        }
        if self.needs_end() {
            p.push("Enter the last date to save.");
        }
        p
    }

    pub fn can_save(&self) -> bool {
        self.problems().is_empty()
            && !self.rrule().is_empty()
            && !(self.once() && self.get("dtstart").is_empty())
            && (self.is_transfer() || self.lines.problem().is_none())
    }

    /// "Repeats monthly on the 15" / "Happens once on Jan 2, 2027".
    pub fn summary(&self) -> String {
        let r = self.rrule();
        let words = if r.is_empty() {
            "—".to_string()
        } else {
            let rule = match self.ends_on() {
                Some(e) if !e.is_empty() => with_until(&r, Some(&e)),
                _ => r,
            };
            let start = self.get("dtstart");
            cadence_label(&rule, (!start.is_empty()).then_some(start.as_str()))
        };
        format!(
            "{} {words}",
            if self.once() { "Happens" } else { "Repeats" }
        )
    }

    pub fn title(&self) -> String {
        match &self.existing {
            Some(e) => format!("Edit {}", e.name),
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
                    let r = if self.cadence() == Cadence::Custom {
                        rrule.clone()
                    } else {
                        carry_rule_extras(&rrule, &e.rrule)
                    };
                    b.insert("rrule".into(), json!(r));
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
        b.insert("payee_match".into(), json!(self.get("payee_match")));
        b.insert(
            "payee_match_text".into(),
            if self.payee_rule() {
                json!(self.get("payee_match_text").trim())
            } else {
                Value::Null
            },
        );
        // An unrelated edit keeps the lines already saved on the schedule.
        if !transfer && !(self.existing.is_some() && self.lines == self.original_lines) {
            b.extend(self.lines.body());
        }
        // Statement-cycle sizing only on a payment to a card; all three null turns it off.
        if self.card(accounts).is_some() {
            let pa = self.get("payment_amount");
            if !pa.is_empty() {
                b.insert("payment_amount".into(), json!(pa));
                b.insert("later_estimate".into(), json!(self.get("later_estimate")));
                b.insert(
                    "later_window".into(),
                    json!(num(&self.get("later_window"), 6)),
                );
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

    /// Open the Lines section; with no lines yet it starts with two empty ones.
    pub fn open_lines(&mut self) {
        self.lines_open = true;
        if self.lines.lines.is_empty() {
            self.lines
                .set_lines(vec![LineDraft::default(), LineDraft::default()]);
        }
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
    }

    #[test]
    fn an_edit_sends_the_rule_only_when_the_cadence_changed() {
        let e = existing("FREQ=MONTHLY;BYMONTHDAY=3;UNTIL=20271231\nEXDATE:20270203");
        let mut f = ScheduleForm::new(&accounts(), Some(&e), None, "2026-12-14");
        assert_eq!(f.cadence(), Cadence::Monthly);
        assert_eq!(f.get("amount"), "-15.9900");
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
    fn lines_need_two_with_amounts_and_add_up_exactly() {
        let mut f = ScheduleForm::new(&accounts(), None, None, "2026-12-14");
        f.set("payee", "Example Utility");
        f.set("amount", "-95.00");
        f.open_lines();
        assert_eq!(f.lines.lines.len(), 2);
        assert!(!f.can_save());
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
