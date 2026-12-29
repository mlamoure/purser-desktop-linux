//! Edit a suggestion and accept it in one decision, in the side sheet (§17.4 "Forms"): a
//! recommended schedule's Edit first (payee, memo, how it repeats, the first date, the amount,
//! the category or transfer), a trade rule's Edit & accept, a split's Edit…. Keep backing ids
//! attached to their line, including when a different line is removed.
use super::*;
use crate::attention::wire::Suggestion;
use crate::attention::words;
use crate::kit::date_field::DateField;
use crate::kit::field::{Choice, Field, Opt, money_input, tag};
use crate::kit::payee_field::PayeeField;
use crate::kit::sheet::Sheet;
use crate::payees::Source;
use crate::register::{
    category::{self, Offer},
    forms::{SplitDraft, SplitLine},
    wire::Named,
};
use crate::ui::PressExt as _;
use serde_json::{Value, json};

/// How a recommended schedule repeats: the web's recurrence control (`RecurrenceInput`), a
/// choice of the shapes detection proposes, the day each falls on, or a custom rule.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Repeat {
    Monthly,
    Weeks(u8),
    Custom,
}

impl Repeat {
    const OPTIONS: [(&'static str, &'static str); 5] = [
        ("monthly", "Every month"),
        ("weeks-1", "Every week"),
        ("weeks-2", "Every 2 weeks"),
        ("weeks-4", "Every 4 weeks"),
        ("custom", "Custom recurrence"),
    ];

    fn key(self) -> &'static str {
        match self {
            Repeat::Monthly => "monthly",
            Repeat::Weeks(1) => "weeks-1",
            Repeat::Weeks(2) => "weeks-2",
            Repeat::Weeks(_) => "weeks-4",
            Repeat::Custom => "custom",
        }
    }

    fn from_key(k: &str) -> Repeat {
        match k {
            "monthly" => Repeat::Monthly,
            "weeks-1" => Repeat::Weeks(1),
            "weeks-2" => Repeat::Weeks(2),
            "weeks-4" => Repeat::Weeks(4),
            _ => Repeat::Custom,
        }
    }
}

/// A rule as the control shows it: its shape, the day of the month, the weekday.
fn read_rule(rrule: &str) -> (Repeat, String, String) {
    if let Some(day) = rrule.strip_prefix("FREQ=MONTHLY;BYMONTHDAY=")
        && !day.is_empty()
        && day.len() <= 2
        && day.chars().all(|c| c.is_ascii_digit())
    {
        return (Repeat::Monthly, day.into(), "MO".into());
    }
    if let Some(rest) = rrule.strip_prefix("FREQ=WEEKLY;") {
        let (interval, byday) = match rest.split_once(';') {
            Some((i, b)) => (i.strip_prefix("INTERVAL=").and_then(|n| n.parse().ok()), b),
            None => (Some(1), rest),
        };
        let day = byday.strip_prefix("BYDAY=").unwrap_or_default();
        if let Some(n @ (1 | 2 | 4)) = interval
            && crate::bills::cadence::WEEKDAYS
                .iter()
                .any(|(k, _)| *k == day)
        {
            return (Repeat::Weeks(n), "1".into(), day.into());
        }
    }
    (Repeat::Custom, "1".into(), "MO".into())
}

/// The control's state as a rule.
fn build_rule(repeat: Repeat, day: &str, weekday: &str, custom: &str) -> String {
    match repeat {
        Repeat::Monthly => format!("FREQ=MONTHLY;BYMONTHDAY={}", day.trim()),
        Repeat::Weeks(1) => format!("FREQ=WEEKLY;BYDAY={weekday}"),
        Repeat::Weeks(n) => format!("FREQ=WEEKLY;INTERVAL={n};BYDAY={weekday}"),
        Repeat::Custom => custom.trim().to_string(),
    }
}

/// What is wrong with a typed day of the month (the web's `min=1 max=31`).
fn day_problem(day: &str) -> Option<&'static str> {
    match day.trim().parse::<u32>() {
        Ok(1..=31) => None,
        _ => Some("Type a day of the month from 1 to 31."),
    }
}

/// The recurrence control's parts.
struct Recurrence {
    repeat: Choice,
    day: Entity<InputState>,
    weekday: Choice,
    custom: Entity<InputState>,
}

impl Recurrence {
    fn new(rrule: &str, w: &mut Window, cx: &mut Context<AttentionPage>) -> Self {
        let (repeat, day, weekday) = read_rule(rrule);
        Recurrence {
            repeat: Choice::new(
                Opt::list(&Repeat::OPTIONS),
                repeat.key(),
                false,
                w,
                cx,
                |_, _, _, cx| cx.notify(),
            ),
            day: input(&day, w, cx),
            weekday: Choice::new(
                Opt::list(&crate::bills::cadence::WEEKDAYS),
                &weekday,
                false,
                w,
                cx,
                |_, _, _, cx| cx.notify(),
            ),
            custom: input(rrule, w, cx),
        }
    }

    fn repeat(&self, cx: &App) -> Repeat {
        Repeat::from_key(&self.repeat.value(cx).unwrap_or_default())
    }

    fn rule(&self, cx: &App) -> Result<String, String> {
        let repeat = self.repeat(cx);
        let day = self.day.read(cx).value().to_string();
        if repeat == Repeat::Monthly
            && let Some(p) = day_problem(&day)
        {
            return Err(p.into());
        }
        let rule = build_rule(
            repeat,
            &day,
            &self.weekday.value(cx).unwrap_or_else(|| "MO".into()),
            &self.custom.read(cx).value(),
        );
        if rule.is_empty() {
            return Err("Type the rule, such as FREQ=MONTHLY;BYMONTHDAY=15.".into());
        }
        Ok(rule)
    }
}

struct Line {
    target: Choice,
    amount: Entity<InputState>,
    memo: Entity<InputState>,
    backing: Vec<String>,
}
pub(super) struct Editor {
    pub(super) suggestion: Suggestion,
    pub(super) saving: bool,
    fields: Vec<(&'static str, &'static str, Entity<InputState>)>,
    /// A suggested schedule's payee, over its input in `fields`: it completes from the
    /// ledger's payees (server #1591).
    payee: Option<PayeeField>,
    choices: Vec<(&'static str, &'static str, Choice)>,
    recurrence: Option<Recurrence>,
    first_date: Option<Entity<DateField>>,
    lines: Vec<Line>,
    accounts: Vec<Named>,
    categories: Vec<Named>,
    problem: Option<String>,
}

fn input(value: &str, w: &mut Window, cx: &mut Context<AttentionPage>) -> Entity<InputState> {
    cx.new(|cx| {
        let mut i = InputState::new(w, cx);
        i.set_value(value.to_string(), w, cx);
        i
    })
}
fn select(options: Vec<Opt>, v: &str, w: &mut Window, cx: &mut Context<AttentionPage>) -> Choice {
    // Categories, accounts: a searchable list (§17.3).
    Choice::new(options, v, true, w, cx, |_, _, _, cx| cx.notify())
}
fn plain(options: Vec<Opt>, v: &str, w: &mut Window, cx: &mut Context<AttentionPage>) -> Choice {
    Choice::new(options, v, false, w, cx, |_, _, _, cx| cx.notify())
}
fn target(d: &Value) -> String {
    d["counterparty_account"]
        .as_str()
        .filter(|v| !v.is_empty())
        .map(|v| format!("[{v}]"))
        .unwrap_or_else(|| d["category"].as_str().unwrap_or_default().into())
}
fn changes(d: &Value, values: &Value) -> Value {
    let mut edits = json!({});
    if let Some(fields) = values.as_object() {
        for (k, v) in fields {
            let text = v.as_str().unwrap_or_default();
            if k == "target" {
                if text != target(d) {
                    let account = text.strip_prefix('[').and_then(|v| v.strip_suffix(']'));
                    let category = (!text.is_empty() && account.is_none()).then_some(text);
                    if category != d["category"].as_str() {
                        edits["category"] = json!(category);
                    }
                    if account != d["counterparty_account"].as_str() {
                        edits["counterparty_account"] = json!(account);
                    }
                }
            } else if k == "amount"
                && crate::bills::form::edit_text(d[k].as_str().unwrap_or_default())
                    == crate::bills::form::edit_text(text)
            {
                // The same amount, written with fewer places ("-11.99" for "-11.9900").
            } else if d[k].as_str().unwrap_or_default() != text {
                edits[k] = json!((!text.is_empty()).then_some(text));
            }
        }
    }
    if (edits.get("memo").is_some() || edits.get("payee").is_some())
        && let Some(label) = [&values["memo"], &values["payee"], &d["name"]]
            .iter()
            .filter_map(|v| v.as_str())
            .find(|s| !s.trim().is_empty())
    {
        edits["name"] = json!(label.trim());
    }
    edits
}

fn split_changes(split: &SplitDraft, backing: &[Vec<String>]) -> Result<Value, String> {
    if let Some(problem) = split.problem() {
        return Err(problem.into());
    }
    let mut lines = vec![];
    for (l, ids) in split.lines.iter().zip(backing) {
        if l.category.is_empty() && l.amount.trim().is_empty() {
            if !ids.is_empty() || !l.memo.trim().is_empty() {
                return Err("Complete the line or remove it.".into());
            }
            continue;
        }
        lines.push(json!({"target":l.category,"amount":l.amount.trim(),"memo":(!l.memo.trim().is_empty()).then_some(l.memo.trim()),"backing_ids":ids}));
    }
    Ok(json!({"lines":lines}))
}

impl Editor {
    fn options(&self, v: &str, amount: &str) -> Vec<Opt> {
        let mut options = category::options(
            &self.categories,
            &self.accounts,
            self.suggestion.draft_str("account").unwrap_or_default(),
            v,
            Offer {
                credit: crate::bills::rows::sign(amount) > 0,
                transfers: true,
                securities_trade: false,
            },
        )
        .into_iter()
        .map(|(v, l)| Opt::new(v, l))
        .collect::<Vec<_>>();
        if !v.is_empty() {
            options.insert(0, Opt::new("", "—"));
        }
        options
    }
    fn line(&self, d: &Value, w: &mut Window, cx: &mut Context<AttentionPage>) -> Line {
        let value = d["target"].as_str().unwrap_or_default();
        let amount = d["amount"].as_str().unwrap_or_default();
        Line {
            target: select(self.options(value, amount), value, w, cx),
            amount: money_input(crate::bills::form::edit_text(amount), "-12.50", w, cx),
            memo: input(d["memo"].as_str().unwrap_or_default(), w, cx),
            backing: d["backing_ids"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(String::from)
                .collect(),
        }
    }
    fn new(
        s: Suggestion,
        today: &str,
        payees: Source,
        w: &mut Window,
        cx: &mut Context<AttentionPage>,
    ) -> Self {
        let mut editor = Self {
            suggestion: s,
            saving: false,
            fields: vec![],
            payee: None,
            choices: vec![],
            recurrence: None,
            first_date: None,
            lines: vec![],
            accounts: vec![],
            categories: vec![],
            problem: None,
        };
        let d = editor.suggestion.draft.clone();
        let get = |k: &str| d[k].as_str().unwrap_or_default().to_string();
        match editor.suggestion.kind.as_str() {
            "trade_rule" => {
                editor
                    .fields
                    .push(("match_text", "Text", input(&get("match_text"), w, cx)));
                for (key, label, opts) in [
                    (
                        "match_field",
                        "Look in",
                        Opt::list(&[
                            ("payee_or_description", "Payee or bank text"),
                            ("payee", "Payee"),
                            ("description", "Bank text"),
                        ]),
                    ),
                    (
                        "match_mode",
                        "How",
                        Opt::list(&[
                            ("prefix", "Starts with"),
                            ("contains", "Contains"),
                            ("equals", "Is"),
                        ]),
                    ),
                    (
                        "direction",
                        "Direction",
                        Opt::list(&[
                            ("", "Either direction"),
                            ("credit", "Money in (sells)"),
                            ("debit", "Money out (buys)"),
                        ]),
                    ),
                ] {
                    editor
                        .choices
                        .push((key, label, plain(opts, &get(key), w, cx)));
                }
            }
            "split" => {
                for l in d["lines"].as_array().into_iter().flatten() {
                    editor.lines.push(editor.line(l, w, cx));
                }
            }
            _ => {
                let payee = input(&get("payee"), w, cx);
                editor.payee = Some(PayeeField::new(&payee, payees, &get("account"), w, cx));
                editor.fields.push(("payee", "Payee", payee));
                editor
                    .fields
                    .push(("memo", "Memo", input(&get("memo"), w, cx)));
                editor.recurrence = Some(Recurrence::new(&get("rrule"), w, cx));
                let first = Some(get("dtstart")).filter(|v| !v.is_empty());
                editor.first_date =
                    Some(cx.new(|cx| DateField::new("First date", first, today, w, cx)));
                editor.fields.push((
                    "amount",
                    "Amount (negative for money out)",
                    money_input(
                        crate::bills::form::edit_text(&get("amount")),
                        "-12.50",
                        w,
                        cx,
                    ),
                ));
                let value = target(&d);
                editor.choices.push((
                    "target",
                    "Category, or transfer to",
                    select(editor.options(&value, &get("amount")), &value, w, cx),
                ));
            }
        }
        editor
    }
    /// The text fields Enter moves on from (§17.4 "Forms").
    fn text_fields(&self, cx: &App) -> Vec<FocusHandle> {
        let mut out: Vec<FocusHandle> = self
            .fields
            .iter()
            .map(|(_, _, i)| i.read(cx).focus_handle(cx))
            .collect();
        if let Some(r) = &self.recurrence {
            out.push(r.day.read(cx).focus_handle(cx));
            out.push(r.custom.read(cx).focus_handle(cx));
        }
        for l in &self.lines {
            out.push(l.amount.read(cx).focus_handle(cx));
            out.push(l.memo.read(cx).focus_handle(cx));
        }
        out
    }
    /// Put the focus in the first field.
    fn focus_first(&self, w: &mut Window, cx: &mut App) {
        if let Some((_, _, i)) = self.fields.first() {
            i.update(cx, |i, cx| i.focus(w, cx));
        } else if let Some(l) = self.lines.first() {
            l.target.focus(w, cx);
        }
    }
    fn sync(&mut self, w: &mut Window, cx: &mut Context<AttentionPage>) {
        for ix in 0..self.lines.len() {
            let l = &self.lines[ix];
            let v = l.target.value(cx).unwrap_or_default();
            let opts = self.options(&v, &l.amount.read(cx).value());
            self.lines[ix].target.sync(opts, &v, w, cx);
        }
        if let Some(pos) = self.choices.iter().position(|(k, _, _)| *k == "target") {
            let v = self.choices[pos].2.value(cx).unwrap_or_default();
            let amount = self
                .fields
                .iter()
                .find(|(k, _, _)| *k == "amount")
                .map(|(_, _, i)| i.read(cx).value().to_string())
                .unwrap_or_default();
            let opts = self.options(&v, &amount);
            self.choices[pos].2.sync(opts, &v, w, cx);
        }
    }
    fn split(&self, cx: &App) -> SplitDraft {
        SplitDraft {
            total: self
                .suggestion
                .draft_str("amount")
                .unwrap_or_default()
                .into(),
            lines: self
                .lines
                .iter()
                .map(|l| SplitLine {
                    category: l.target.value(cx).unwrap_or_default(),
                    amount: l.amount.read(cx).value().to_string(),
                    memo: l.memo.read(cx).value().to_string(),
                })
                .collect(),
        }
    }
    fn edits(&self, cx: &App) -> Result<Value, String> {
        if self.suggestion.kind == "split" {
            return split_changes(
                &self.split(cx),
                &self
                    .lines
                    .iter()
                    .map(|l| l.backing.clone())
                    .collect::<Vec<_>>(),
            );
        }
        let mut values = json!({});
        for (key, _, i) in &self.fields {
            let v = i.read(cx).value();
            if *key == "match_text" && v.trim().is_empty() {
                return Err("Enter the text to match.".into());
            }
            if *key == "amount"
                && let Some(p) = crate::kit::field::money_problem(&v)
            {
                return Err(p.into());
            }
            values[*key] = json!(v.trim());
        }
        if let Some(r) = &self.recurrence {
            values["rrule"] = json!(r.rule(cx)?);
        }
        if let Some(date) = &self.first_date {
            values["dtstart"] = json!(date.read(cx).current(cx)?.unwrap_or_default());
        }
        for (key, _, c) in &self.choices {
            values[*key] = json!(c.value(cx).unwrap_or_default());
        }
        Ok(changes(&self.suggestion.draft, &values))
    }
}

impl AttentionPage {
    pub(super) fn start_edit(&mut self, key: &str, w: &mut Window, cx: &mut Context<Self>) {
        let id = key.trim_start_matches("s:").to_string();
        let Some(s) = self.model.find_suggestion(&id).cloned() else {
            return;
        };
        let today = self
            .model
            .today
            .clone()
            .unwrap_or_else(crate::bills::dates::today);
        self.edit_return.remember(w, cx);
        let editor = Editor::new(s, &today, Source::of(self.backend.clone()), w, cx);
        editor.focus_first(w, cx);
        self.editor = Some(editor);
        self.model.errors.remove(key);
        cx.notify();
        if let Some(api) = self.state.read(cx).api.clone() {
            let rx = crate::net::spawn(async move {
                let accounts = api
                    .get_list::<Named>("/accounts?include_hidden=true")
                    .await?;
                let categories = api.get_list::<Named>("/categories").await?;
                Ok::<_, crate::net::NetError>((accounts, categories))
            });
            cx.spawn_in(w, async move |weak, cx| {
                let r = rx
                    .recv()
                    .await
                    .unwrap_or_else(|e| Err(crate::net::NetError::Other(e.to_string())));
                weak.update_in(cx, |this, w, cx| {
                    let Some(editor) = this.editor.as_mut().filter(|e| e.suggestion.id == id)
                    else {
                        return;
                    };
                    match r {
                        Ok((a, c)) => {
                            editor.accounts = a;
                            editor.categories = c;
                            editor.sync(w, cx);
                        }
                        Err(e) => {
                            this.state.update(cx, |s, cx| s.request_failed(&e, cx));
                            let (sentence, _) = crate::kit::notice::error_sentence(&e);
                            editor.problem =
                                Some(format!("Could not load the category choices. {sentence}"));
                        }
                    }
                    cx.notify();
                })
                .ok();
            })
            .detach();
        }
    }
    fn save_edit(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = &mut self.editor else {
            return;
        };
        editor.problem = None;
        let s = &editor.suggestion;
        let key = format!("s:{}", s.id);
        if self.model.busy.contains(&key) {
            return;
        }
        if self
            .model
            .find_suggestion(&s.id)
            .is_none_or(|now| now.draft != s.draft)
        {
            editor.problem =
                Some("This suggestion changed. Close the editor and review it again.".into());
            cx.notify();
            return;
        }
        let edits = match editor.edits(cx) {
            Ok(e) => e,
            Err(e) => {
                editor.problem = Some(e);
                cx.notify();
                return;
            }
        };
        let body = if edits == json!({}) {
            json!({"decision":"accept","reject_scope":"exact"})
        } else {
            json!({"decision":"edit_then_accept","edits":edits,"reject_scope":"exact"})
        };
        editor.saving = true;
        self.model.busy.insert(key.clone());
        self.model.errors.remove(&key);
        // A successful edit has the same follow-up as accepting the original,
        // notably the second, explicit activation step for a trade rule.
        let effect = Effect::Call {
            method: "POST",
            path: format!("/suggestions/{}/decide", s.id),
            body: Some(body),
            then: Then::Decide {
                id: s.id.clone(),
                kind: s.kind.clone(),
                decision: "accept",
            },
        };
        self.run(vec![effect], w, cx);
    }

    /// Close the sheet without saving; the focus goes back where it was.
    pub(super) fn close_edit(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.editor.take().is_some() {
            self.edit_return.restore(&self.focus, w, cx);
            cx.notify();
        }
    }

    /// The editor's side sheet, over the page's right side.
    pub(super) fn edit_sheet(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let editor = self.editor.as_ref().expect("editing");
        let s = &editor.suggestion;
        let key = format!("s:{}", s.id);
        let busy = self.model.busy.contains(&key);
        let (title, save) = match s.kind.as_str() {
            "split" => ("Edit split", "Save split"),
            "trade_rule" => ("Edit rule", "Create draft rule"),
            _ => ("Edit scheduled transaction", "Create with edits"),
        };
        let mut sheet = Sheet::new("suggestion", title)
            .subtitle(crate::attention::words::headline(&s.headline))
            .focus(&self.panel_focus)
            .next_on_enter(editor.text_fields(cx));
        let t = tokens(cx);
        let text_field = |k: &str, label: &str, i: &Entity<InputState>| {
            let control = match &editor.payee {
                Some(payee) if k == "payee" => payee.element("suggestion-payee", label, cx),
                _ => tag(
                    format!("suggestion-{k}"),
                    Input::new(i).aria_label(label.to_string()),
                )
                .w_full(),
            };
            Field::new(format!("suggestion-{k}-field"), label.to_string()).child(control)
        };
        let choice_field = |k: &str, label: &str, c: &Choice| {
            Field::new(format!("suggestion-{k}-field"), label.to_string()).child(
                tag(
                    format!("suggestion-{k}"),
                    c.element(format!("suggestion-{k}-choice"), label, false),
                )
                .w_full(),
            )
        };
        let inline = |words: &'static str| {
            div()
                .text_sm()
                .text_color(hsla(t.text_secondary))
                .child(words)
        };
        // The web form's order: payee, memo, how it repeats, the first date, the amount, the
        // category; a trade rule's text, then its choices.
        for (k, label, i) in editor.fields.iter().filter(|(k, _, _)| *k != "amount") {
            sheet = sheet.child(text_field(k, label, i));
        }
        if let Some(r) = &editor.recurrence {
            let repeat = r.repeat(cx);
            let detail = match repeat {
                Repeat::Monthly => div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(inline("On day"))
                    .child(
                        tag(
                            "suggestion-day",
                            Input::new(&r.day).aria_label("Day of month"),
                        )
                        .w(px(72.0)),
                    )
                    .child(inline("of the month")),
                Repeat::Weeks(_) => div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(inline("On"))
                    .child(
                        tag(
                            "suggestion-weekday",
                            r.weekday
                                .element("suggestion-weekday-choice", "Day of week", false),
                        )
                        .flex_1(),
                    ),
                Repeat::Custom => tag(
                    "suggestion-custom",
                    Input::new(&r.custom).aria_label("Custom recurrence rule"),
                )
                .w_full(),
            };
            sheet = sheet.child(
                Field::new("suggestion-rrule-field", "Repeats")
                    .child(
                        tag(
                            "suggestion-rrule",
                            r.repeat
                                .element("suggestion-rrule-choice", "Repeats", false),
                        )
                        .w_full(),
                    )
                    .child(detail.mt_2()),
            );
        }
        if let Some(date) = &editor.first_date {
            sheet = sheet.child(
                Field::new("suggestion-dtstart-field", "First date")
                    .child(tag("suggestion-dtstart", date.clone()).w_full()),
            );
        }
        for (k, label, i) in editor.fields.iter().filter(|(k, _, _)| *k == "amount") {
            sheet = sheet.child(text_field(k, label, i));
        }
        for (k, label, c) in &editor.choices {
            sheet = sheet.child(choice_field(k, label, c));
        }
        if s.kind == "split" {
            let split = editor.split(cx);
            sheet = sheet.child(div().text_sm().child(format!(
                "Total {} · Left to assign {}",
                words::money(Some(&split.total)),
                split
                    .left()
                    .map(crate::bills::form::from_units)
                    .map(|l| words::money(Some(&l)))
                    .unwrap_or_else(|| "—".into())
            )));
            for (ix, l) in editor.lines.iter().enumerate() {
                let n = ix + 1;
                sheet = sheet.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .py_2()
                        .border_t_1()
                        .border_color(hsla(t.border))
                        .child(
                            div()
                                .text_sm()
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .child(format!(
                                    "Line {n} · {}",
                                    words::plural(
                                        l.backing.len() as i64,
                                        "linked bank transaction",
                                        "linked bank transactions"
                                    )
                                )),
                        )
                        .child(
                            Field::new(
                                format!("suggestion-target-{n}-field"),
                                "Category, or transfer to",
                            )
                            .child(
                                tag(
                                    format!("suggestion-target-{n}"),
                                    l.target.element(
                                        format!("suggestion-target-{n}-choice"),
                                        "Category, or transfer to",
                                        false,
                                    ),
                                )
                                .w_full(),
                            ),
                        )
                        .child(
                            Field::new(format!("suggestion-amount-{n}-field"), "Amount").child(
                                tag(
                                    format!("suggestion-amount-{n}"),
                                    Input::new(&l.amount).aria_label("Amount"),
                                )
                                .w_full(),
                            ),
                        )
                        .child(
                            Field::new(format!("suggestion-memo-{n}-field"), "Memo")
                                .optional()
                                .child(
                                    tag(
                                        format!("suggestion-memo-{n}"),
                                        Input::new(&l.memo).aria_label("Memo"),
                                    )
                                    .w_full(),
                                ),
                        )
                        .child(tag(
                            format!("suggestion-remove-{n}"),
                            crate::kit::controls::button(
                                format!("suggestion-remove-{n}"),
                                "Remove line",
                                crate::kit::controls::Kind::Quiet,
                            )
                            .on_press(ui::pressed(
                                cx,
                                move |this, _, cx| {
                                    if let Some(e) = &mut this.editor
                                        && ix < e.lines.len()
                                    {
                                        e.lines.remove(ix);
                                        cx.notify();
                                    }
                                },
                            )),
                        )),
                );
            }
            sheet = sheet.child(tag(
                "suggestion-add",
                crate::kit::controls::button(
                    "suggestion-add",
                    "Add line",
                    crate::kit::controls::Kind::Standard,
                )
                .on_press(ui::pressed(cx, |this, w, cx| {
                    if let Some(e) = &mut this.editor {
                        let mut draft = e.split(cx);
                        draft.add_line();
                        let amount = draft.lines.last().map(|l| l.amount.clone());
                        e.lines.push(e.line(&json!({"amount":amount}), w, cx));
                        cx.notify();
                    }
                })),
            ));
        }
        let problem = editor
            .problem
            .clone()
            .or_else(|| self.model.errors.get(&key).cloned());
        sheet
            .error(problem)
            .save(save, !busy, busy)
            .on_save(ui::pressed(cx, |this, w, cx| this.save_edit(w, cx)))
            .on_cancel(ui::pressed(cx, |this, w, cx| this.close_edit(w, cx)))
            .over_page()
            .render(cx)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_recurrence_control_reads_and_writes_the_web_shapes() {
        assert_eq!(
            read_rule("FREQ=MONTHLY;BYMONTHDAY=15"),
            (Repeat::Monthly, "15".into(), "MO".into())
        );
        assert_eq!(
            read_rule("FREQ=WEEKLY;INTERVAL=2;BYDAY=FR"),
            (Repeat::Weeks(2), "1".into(), "FR".into())
        );
        assert_eq!(read_rule("FREQ=WEEKLY;BYDAY=TU").0, Repeat::Weeks(1));
        assert_eq!(read_rule("FREQ=MONTHLY;BYMONTHDAY=1,15").0, Repeat::Custom);
        assert_eq!(
            read_rule("FREQ=WEEKLY;INTERVAL=3;BYDAY=MO").0,
            Repeat::Custom
        );
        assert_eq!(
            build_rule(Repeat::Monthly, " 3 ", "MO", ""),
            "FREQ=MONTHLY;BYMONTHDAY=3"
        );
        assert_eq!(
            build_rule(Repeat::Weeks(1), "1", "WE", ""),
            "FREQ=WEEKLY;BYDAY=WE"
        );
        assert_eq!(
            build_rule(Repeat::Weeks(4), "1", "SU", ""),
            "FREQ=WEEKLY;INTERVAL=4;BYDAY=SU"
        );
        assert_eq!(
            build_rule(Repeat::Custom, "1", "MO", " FREQ=YEARLY "),
            "FREQ=YEARLY"
        );
        assert_eq!(day_problem("31"), None);
        assert!(day_problem("32").is_some());
        assert!(day_problem("x").is_some());
    }
    #[test]
    fn schedule_transfer_clears_category_and_renames() {
        let draft = json!({"category":"food","payee":"Cafe","memo":"Old"});
        assert_eq!(
            changes(
                &draft,
                &json!({"payee":"Cafe","memo":"","target":"[savings]"})
            ),
            json!({"name":"Cafe","memo":null,"category":null,"counterparty_account":"savings"})
        );
        assert_eq!(
            changes(
                &draft,
                &json!({"target":"food","memo":"Old","payee":"Cafe"})
            ),
            json!({})
        );
    }
    #[test]
    fn trade_rule_can_clear_direction() {
        assert_eq!(
            changes(
                &json!({"direction":"debit","match_text":"Broker"}),
                &json!({"direction":"","match_text":"Broker"})
            ),
            json!({"direction":null})
        );
    }
    #[test]
    fn split_keeps_backing_and_exact_amounts() {
        let mut draft = SplitDraft {
            total: "-1.20".into(),
            lines: vec![
                SplitLine {
                    category: "food".into(),
                    amount: "-0.1234".into(),
                    memo: "".into(),
                },
                SplitLine {
                    category: "[bank]".into(),
                    amount: "-1.0766".into(),
                    memo: "Transfer".into(),
                },
            ],
        };
        let ids = vec![vec![], vec!["row".to_string()]];
        let body = split_changes(&draft, &ids).unwrap();
        assert_eq!(
            body["lines"][1],
            json!({"target":"[bank]","amount":"-1.0766","memo":"Transfer","backing_ids":["row"]})
        );
        draft.lines[1].amount = "-1.0765".into();
        assert!(split_changes(&draft, &ids).is_err());
    }
}
