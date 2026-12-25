//! The Budgets page's forms, each in the side sheet (`kit::sheet`): New budget (the web's
//! `NewBudgetPanel.tsx`: a name, the month it starts, and a starting point — spending history,
//! a copy of another budget, or blank), Rename (and Rename and restore when an archived
//! budget's name was taken meanwhile), Add a category, This month only, and Set amounts by
//! month.

use super::model::{self, basis_label};
use super::{BudgetsPage, Purpose, Write};
use crate::appearance::{hsla, tokens};
use crate::kit::controls;
use crate::kit::field::{Choice, Field, Opt, money_input};
use crate::kit::sheet::Sheet;
use crate::kit::values;
use crate::pages::bills::widgets::text_input;
use crate::pages::spending::shared::{list, txt};
use crate::ui::{self, PressExt as _};
use chrono::{Months, NaiveDate as Date};
use gpui::{AnyElement, Context, Entity, Focusable as _, IntoElement, Window, div, prelude::*, px};
use gpui_component::checkbox::Checkbox;
use gpui_component::input::InputState;
use serde_json::{Value, json};
use std::collections::HashMap;

type Input = Entity<InputState>;

pub(super) enum Form {
    New(Box<NewForm>),
    Rename(RenameForm),
    Add(AddForm),
    MonthOnly(AmountForm),
    Seasonal(SeasonalForm),
}

pub(super) struct NewForm {
    name: Input,
    start: Choice,
    /// The month the person chose ("2026-12"); none: the copy's start, else this month.
    start_month: Option<String>,
    from: &'static str,
    lookback: u8,
    lookback_choice: Choice,
    copy: Choice,
    copy_from: String,
    activate: bool,
    /// Suggested lines, per lookback, so switching back and forth loses nothing.
    drafts: HashMap<u8, Vec<Draft>>,
    name_error: Option<String>,
    error: Option<String>,
}

struct Draft {
    category: String,
    kind: String,
    depth: usize,
    include: bool,
    yearly: bool,
    amount: Input,
    basis: String,
}

pub(super) struct RenameForm {
    name: Input,
    restore: bool,
    error: Option<String>,
}

pub(super) struct AddForm {
    category: Choice,
    chosen: String,
    yearly: bool,
    amount: Input,
    error: Option<String>,
}

pub(super) struct AmountForm {
    category: String,
    amount: Input,
    error: Option<String>,
}

pub(super) struct SeasonalForm {
    category: String,
    months: Vec<Input>,
    base: String,
    error: Option<String>,
}

impl Form {
    /// A failed save: the message beside what it concerns (a taken name beside the name).
    pub(super) fn fail(&mut self, sentence: String, conflict: bool) {
        match self {
            Form::New(f) if conflict => f.name_error = Some(sentence),
            Form::New(f) => f.error = Some(sentence),
            Form::Rename(f) => f.error = Some(sentence),
            Form::Add(f) => f.error = Some(sentence),
            Form::MonthOnly(f) => f.error = Some(sentence),
            Form::Seasonal(f) => f.error = Some(sentence),
        }
    }

    fn first_focus(&self, cx: &gpui::App) -> Option<gpui::FocusHandle> {
        match self {
            Form::New(f) => Some(f.name.focus_handle(cx)),
            Form::Rename(f) => Some(f.name.focus_handle(cx)),
            Form::Add(_) => None,
            Form::MonthOnly(f) => Some(f.amount.focus_handle(cx)),
            Form::Seasonal(f) => f.months.first().map(|m| m.focus_handle(cx)),
        }
    }
}

/// A text field with a value.
fn text(value: &str, w: &mut Window, cx: &mut Context<BudgetsPage>) -> Input {
    let v = value.to_string();
    cx.new(|cx| {
        let mut s = InputState::new(w, cx);
        s.set_value(v, w, cx);
        s
    })
}

fn value(i: &Input, cx: &gpui::App) -> String {
    i.read(cx).value().trim().to_string()
}

/// "2026-12" as the first of its month.
fn month_day(month: &str) -> Option<Date> {
    format!("{month}-01").parse().ok()
}

impl BudgetsPage {
    fn open_form(&mut self, form: Form, w: &mut Window, cx: &mut Context<Self>) {
        self.sheet_return.remember(w, cx);
        if let Some(f) = form.first_focus(cx) {
            w.focus(&f, cx);
        } else {
            w.focus(&self.sheet_focus, cx);
        }
        self.form = Some(form);
        self.menu = None;
        self.editing = None;
        cx.notify();
    }

    pub(super) fn close_form(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.form = None;
        self.data.remove("suggest");
        self.sheet_return.restore(&self.focus, w, cx);
        cx.notify();
    }

    /// New budget; with `copy`, a copy of that budget.
    pub(super) fn open_new(
        &mut self,
        copy: Option<String>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.today.is_none() {
            return;
        }
        let budgets = list(self.data.get("budgets"));
        let unarchived: Vec<&Value> = budgets
            .iter()
            .filter(|b| b["archived_at"].is_null())
            .collect();
        let copy_from = copy
            .clone()
            .or_else(|| unarchived.first().map(|b| txt(b, "id").to_string()))
            .unwrap_or_default();
        let copy_opts: Vec<Opt> = unarchived
            .iter()
            .map(|b| {
                Opt::new(
                    txt(b, "id"),
                    format!(
                        "{}{}",
                        txt(b, "name"),
                        if b["is_active"] == true {
                            " (active)"
                        } else {
                            ""
                        }
                    ),
                )
            })
            .collect();
        let copy_choice = Choice::new(
            copy_opts,
            &copy_from,
            false,
            w,
            cx,
            |p: &mut Self, id, _, cx| {
                if let Some(Form::New(f)) = &mut p.form {
                    f.copy_from = id;
                }
                cx.notify();
            },
        );
        let start = Choice::new(
            Vec::new(),
            "",
            false,
            w,
            cx,
            |p: &mut Self, month, _, cx| {
                if let Some(Form::New(f)) = &mut p.form {
                    f.start_month = Some(month);
                }
                cx.notify();
            },
        );
        let lookback_choice = Choice::new(
            Opt::list(&[("3", "3 months"), ("6", "6 months"), ("12", "12 months")]),
            "12",
            false,
            w,
            cx,
            |p: &mut Self, n, _, cx| {
                let n: u8 = n.parse().unwrap_or(12);
                if let Some(Form::New(f)) = &mut p.form {
                    f.lookback = n;
                }
                p.watch_suggest(n, cx);
            },
        );
        let form = NewForm {
            name: text("", w, cx),
            start,
            start_month: None,
            from: if copy.is_some() { "copy" } else { "history" },
            lookback: 12,
            lookback_choice,
            copy: copy_choice,
            copy_from,
            activate: !budgets.iter().any(|b| b["is_active"] == true),
            drafts: HashMap::new(),
            name_error: None,
            error: None,
        };
        if copy.is_none() {
            self.watch_suggest(12, cx);
        }
        self.open_form(Form::New(Box::new(form)), w, cx);
    }

    fn watch_suggest(&mut self, lookback: u8, cx: &mut Context<Self>) {
        self.data.watch(
            "suggest",
            &format!("/budgets/suggest?lookback_months={lookback}"),
            cx,
        );
        cx.notify();
    }

    /// The suggest read answered: [`BudgetsPage::sync_form`] makes its drafts.
    pub(super) fn fill_suggestions(&mut self, cx: &mut Context<Self>) {
        cx.notify();
    }

    /// Rename; `restore` also restores the archived budget (its name was taken meanwhile).
    pub(super) fn open_rename(
        &mut self,
        restore: bool,
        name: &str,
        error: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.pending_rename = Some((restore, name.to_string(), error));
        cx.notify();
    }

    pub(super) fn open_add(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let names = values::Names::new(
            list(self.data.get("categories"))
                .iter()
                .map(|c| (txt(c, "path").to_string(), txt(c, "name").to_string())),
        );
        let options: Vec<Opt> = list(self.data.get("categories"))
            .iter()
            .map(|c| txt(c, "path"))
            .filter(|p| p.starts_with("expenses.") || p.starts_with("income."))
            .map(|p| Opt::new(p, names.with_parents(p)))
            .collect();
        let category = Choice::new(options, "", true, w, cx, |p: &mut Self, path, _, cx| {
            if let Some(Form::Add(f)) = &mut p.form {
                f.chosen = path;
                f.error = None;
            }
            cx.notify();
        });
        category.focus(w, cx);
        let form = AddForm {
            category,
            chosen: String::new(),
            yearly: false,
            amount: money_input("", "300.00", w, cx),
            error: None,
        };
        self.open_form(Form::Add(form), w, cx);
        if let Some(Form::Add(f)) = &self.form {
            f.category.focus(w, cx);
        }
    }

    pub(super) fn open_month_only(
        &mut self,
        category: String,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (Some(own), Some(view)) = (self.own_line(&category), self.view()) else {
            return;
        };
        let amount = view.shown(&own)["amount"]
            .as_str()
            .map(super::edit_text)
            .unwrap_or_default();
        let form = AmountForm {
            category,
            amount: money_input(amount, "300.00", w, cx),
            error: None,
        };
        self.open_form(Form::MonthOnly(form), w, cx);
    }

    pub(super) fn open_seasonal(
        &mut self,
        category: String,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (Some(own), Some(view)) = (self.own_line(&category), self.view()) else {
            return;
        };
        let shown = view.shown(&own).clone();
        let months = (0..12)
            .map(|i| {
                let v = shown["month_amounts"][i]
                    .as_str()
                    .map(super::edit_text)
                    .unwrap_or_default();
                money_input(v, "", w, cx)
            })
            .collect();
        let base = shown["amount"]
            .as_str()
            .map(|a| values::money(Some(a), "USD"))
            .unwrap_or_else(|| values::MISSING.into());
        let form = SeasonalForm {
            category,
            months,
            base,
            error: None,
        };
        self.open_form(Form::Seasonal(form), w, cx);
    }

    /// Keep the open form in step with the reads (it runs while drawing, with the window).
    pub(super) fn sync_form(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(today) = self.today else { return };
        let budgets = list(self.data.get("budgets")).to_vec();
        let suggest = self.data.get("suggest").clone();
        let Some(Form::New(f)) = &mut self.form else {
            return;
        };
        // The months to start in: three years back to a year ahead, and the copy's own start.
        let source_start = (f.from == "copy")
            .then(|| {
                budgets
                    .iter()
                    .find(|b| txt(b, "id") == f.copy_from)
                    .map(|b| txt(b, "starts_on").get(..7).unwrap_or("").to_string())
            })
            .flatten()
            .filter(|s| !s.is_empty());
        let current = f
            .start_month
            .clone()
            .or_else(|| source_start.clone())
            .unwrap_or_else(|| today.format("%Y-%m").to_string());
        let mut months: Vec<String> = (0..48)
            .filter_map(|i| {
                today
                    .checked_sub_months(Months::new(36))
                    .and_then(|d| d.checked_add_months(Months::new(i)))
            })
            .map(|d| d.format("%Y-%m").to_string())
            .collect();
        if !months.contains(&current) {
            months.push(current.clone());
            months.sort();
        }
        let options = months
            .iter()
            .map(|m| Opt::new(m.clone(), values::month(m)))
            .collect();
        f.start.sync(options, &current, w, cx);
        // Suggestions, once per lookback.
        let lookback = f.lookback;
        if f.from == "history"
            && !f.drafts.contains_key(&lookback)
            && suggest["lookback_months"].as_u64() == Some(u64::from(lookback))
        {
            let mut rows: Vec<&Value> = list(&suggest["rows"])
                .iter()
                .filter(|r| !r["suggested"].is_null())
                .collect();
            rows.sort_by(|a, b| {
                let ka = (a["kind"] != "expense", txt(a, "category"));
                let kb = (b["kind"] != "expense", txt(b, "category"));
                ka.cmp(&kb)
            });
            let drafts = rows
                .into_iter()
                .map(|r| {
                    let s = &r["suggested"];
                    let depth = r["depth"].as_u64().unwrap_or(1) as usize;
                    let top = depth == 2 || (depth == 1 && r["rollup"] == false);
                    let amount = txt(s, "amount");
                    let positive =
                        crate::money::Amount::parse(amount).is_some_and(|a| a.is_positive());
                    let mut basis = basis_label(txt(s, "basis"));
                    if txt(s, "basis") == "median_month" && r["low"] != r["high"] {
                        basis.push_str(&format!(
                            " (months ranged {} to {})",
                            values::money(r["low"].as_str(), "USD"),
                            values::money(r["high"].as_str(), "USD")
                        ));
                    }
                    Draft {
                        category: txt(r, "category").to_string(),
                        kind: txt(r, "kind").to_string(),
                        depth,
                        include: top && positive,
                        yearly: s["period"] == "yearly",
                        amount: money_input(super::edit_text(amount), "", w, cx),
                        basis,
                    }
                })
                .collect();
            f.drafts.insert(lookback, drafts);
        }
    }

    /// A rename asked for without the window (a refused restore): open it now.
    pub(super) fn open_pending(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some((restore, name, error)) = self.pending_rename.take() else {
            return;
        };
        let form = RenameForm {
            name: text(&name, w, cx),
            restore,
            error,
        };
        self.open_form(Form::Rename(form), w, cx);
    }

    /// Save the open form.
    pub(super) fn save_form(&mut self, cx: &mut Context<Self>) {
        let view = self.view();
        let detail = self.data.get("detail").clone();
        let id = self.id.clone();
        let from_start = self.from_start;
        let Some(form) = self.form.as_mut() else {
            return;
        };
        let result: Result<Write, String> = match form {
            Form::New(f) => {
                f.name_error = None;
                f.error = None;
                (|| {
                    let name = value(&f.name, cx);
                    if name.is_empty() {
                        f.name_error = Some("Give the budget a name.".into());
                        return Err(String::new());
                    }
                    let month = f
                        .start
                        .value(cx)
                        .ok_or_else(|| "Choose the month the budget starts.".to_string())?;
                    let start = month_day(&month)
                        .ok_or_else(|| "Choose the month the budget starts.".to_string())?;
                    let mut body = json!({
                        "name": name,
                        "starts_on": start.to_string(),
                        "activate": f.activate,
                    });
                    match f.from {
                        "copy" => {
                            if f.copy_from.is_empty() {
                                return Err("Choose the budget to copy.".into());
                            }
                            body["copy_from"] = json!(f.copy_from);
                        }
                        "history" => {
                            let mut lines = Vec::new();
                            for d in f.drafts.get(&f.lookback).into_iter().flatten() {
                                if !d.include {
                                    continue;
                                }
                                let amount = value(&d.amount, cx);
                                if amount.is_empty() {
                                    return Err("Every ticked category needs an amount.".into());
                                }
                                let period = if d.yearly { "yearly" } else { "monthly" };
                                lines.push(json!({
                                    "category": d.category,
                                    "period": period,
                                    "amount": amount,
                                    "effective_from": model::first(period, start),
                                    "remove": false,
                                }));
                            }
                            if !lines.is_empty() {
                                body["lines"] = json!(lines);
                            }
                        }
                        _ => {}
                    }
                    Ok(Write {
                        method: "POST",
                        path: "/budgets".into(),
                        body: Some(body),
                    })
                })()
                .inspect_err(|e| {
                    if !e.is_empty() {
                        f.error = Some(e.clone());
                    }
                })
            }
            Form::Rename(f) => {
                let name = value(&f.name, cx);
                if name.is_empty() {
                    f.error = Some("Enter a name.".into());
                    Err(String::new())
                } else {
                    let mut body = json!({ "name": name });
                    if f.restore {
                        body["archived"] = json!(false);
                    }
                    Ok(Write::patch(&id, body))
                }
            }
            Form::Add(f) => {
                let amount = value(&f.amount, cx);
                if f.chosen.is_empty() || amount.is_empty() {
                    f.error = Some("Choose a category and enter an amount.".into());
                    Err(String::new())
                } else if !model::valid(&amount) {
                    f.error = Some("Enter an amount (0 or more).".into());
                    Err(String::new())
                } else {
                    let period = if f.yearly { "yearly" } else { "monthly" };
                    let mut entry = json!({
                        "category": f.chosen, "period": period, "amount": amount, "remove": false,
                    });
                    let from = (!from_start)
                        .then(|| view.and_then(|v| v.effective(period)))
                        .flatten();
                    if let Some(day) = from {
                        entry["effective_from"] = json!(day);
                    }
                    Ok(Write::lines(&id, vec![entry]))
                }
            }
            Form::MonthOnly(f) => {
                let amount = value(&f.amount, cx);
                let category = f.category.clone();
                if amount.is_empty() || !model::valid(&amount) {
                    f.error = Some("Enter an amount (0 or more).".into());
                    Err(String::new())
                } else {
                    let own = list(&detail["lines"])
                        .iter()
                        .chain(list(&detail["upcoming_lines"]))
                        .find(|l| txt(l, "category") == category)
                        .cloned();
                    match own.and_then(|own| view?.single_month(&own, &amount)) {
                        Some(entries) => Ok(Write::lines(&id, entries)),
                        None => {
                            f.error = Some("Choose an active monthly line.".into());
                            Err(String::new())
                        }
                    }
                }
            }
            Form::Seasonal(f) => {
                let mut months = Vec::new();
                let mut bad = false;
                for m in &f.months {
                    let a = value(m, cx);
                    if !a.is_empty() && !model::valid(&a) {
                        bad = true;
                    }
                    months.push(if a.is_empty() { Value::Null } else { json!(a) });
                }
                let category = f.category.clone();
                if bad {
                    f.error = Some("Each month's amount must be 0 or more.".into());
                    Err(String::new())
                } else {
                    let seasonal = if months.iter().all(Value::is_null) {
                        Value::Null
                    } else {
                        Value::Array(months)
                    };
                    let own = list(&detail["lines"])
                        .iter()
                        .chain(list(&detail["upcoming_lines"]))
                        .find(|l| txt(l, "category") == category)
                        .cloned();
                    match (own, view) {
                        (Some(own), Some(view)) => {
                            let amount = view.shown(&own)["amount"]
                                .as_str()
                                .unwrap_or("0")
                                .to_string();
                            Ok(Write::lines(
                                &id,
                                view.entries(&own, &amount, Some(seasonal)),
                            ))
                        }
                        _ => Err("This line is no longer in the budget.".into()),
                    }
                }
            }
        };
        match result {
            Ok(write) => self.submit(write, Purpose::Form, cx),
            Err(_) => cx.notify(),
        }
    }

    /// The open form, in the sheet beside the page.
    pub(super) fn form_sheet(
        &mut self,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        self.open_pending(w, cx);
        let t = tokens(cx);
        let busy = self.busy;
        let form = self.form.as_ref()?;
        let budget = txt(self.data.get("detail"), "name").to_string();
        let mut fields = Vec::new();
        let (sheet, error, save) = match form {
            Form::New(f) => {
                let mut body = div().flex().flex_col().gap_3();
                body = body
                    .child(
                        Field::new("budget-name", "Name")
                            .error(f.name_error.clone())
                            .child(text_input("budget-name-input", "Name", &f.name)),
                    )
                    .child(
                        Field::new("budget-start", "Starts")
                            .help(match f.start.value(cx) {
                                Some(m) => format!(
                                    "Monthly lines have no budget before {}.",
                                    values::month(&m)
                                ),
                                None => "Monthly lines have no budget before it.".into(),
                            })
                            .child(f.start.element("budget-start-choice", "Starts", false)),
                    );
                fields.push(f.name.focus_handle(cx));
                let any_copy = self
                    .data
                    .get("budgets")
                    .as_array()
                    .is_some_and(|b| b.iter().any(|b| b["archived_at"].is_null()));
                let mut options = vec![("history", "Spending history")];
                if any_copy {
                    options.push(("copy", "A copy of another budget"));
                }
                options.push(("blank", "Blank"));
                body = body.child(Field::new("budget-from", "Start from").child(
                    crate::kit::field::segmented(
                        "budget-from",
                        "Start from",
                        &options,
                        f.from,
                        cx,
                        |p: &mut Self, key, _, cx| {
                            if let Some(Form::New(f)) = &mut p.form {
                                f.from = key;
                                let n = f.lookback;
                                if key == "history" {
                                    p.watch_suggest(n, cx);
                                }
                            }
                            cx.notify();
                        },
                    ),
                ));
                match f.from {
                    "history" => body = body.child(self.suggestions(f, cx)),
                    "copy" => {
                        body = body.child(
                            Field::new("budget-copy", "Copy")
                                .help(
                                    "The copy starts when that budget does, so the two compare \
                                     month for month; choose another start month to begin later. \
                                     Every line comes across with the amount it has in the start \
                                     month. The copy is a separate budget.",
                                )
                                .child(f.copy.element("budget-copy-choice", "Copy", false)),
                        )
                    }
                    _ => {
                        body = body.child(div().text_sm().text_color(hsla(t.text_secondary)).child(
                            "The budget starts with no lines; add categories once it exists.",
                        ))
                    }
                }
                body = body.child(ui::tagged(
                    "budget-activate",
                    Checkbox::new("budget-activate")
                        .label("Make it the active budget")
                        .checked(f.activate)
                        .tab_stop(true)
                        .on_press(ui::pressed(cx, |p: &mut Self, _, cx| {
                            if let Some(Form::New(f)) = &mut p.form {
                                f.activate = !f.activate;
                            }
                            cx.notify();
                        })),
                ));
                (
                    Sheet::new("budget-sheet", "New budget")
                        .width(px(560.))
                        .child(body),
                    f.error.clone(),
                    "Create budget",
                )
            }
            Form::Rename(f) => {
                fields.push(f.name.focus_handle(cx));
                (
                    Sheet::new("budget-sheet", "Rename budget")
                        .context(budget.clone())
                        .child(Field::new("budget-rename", "Budget name").child(text_input(
                            "budget-rename-input",
                            "Budget name",
                            &f.name,
                        ))),
                    f.error.clone(),
                    if f.restore {
                        "Rename and restore"
                    } else {
                        "Save"
                    },
                )
            }
            Form::Add(f) => {
                fields.push(f.amount.focus_handle(cx));
                let body = div()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(
                        Field::new("budget-add-category", "Category").child(f.category.element(
                            "budget-add-category-choice",
                            "Category to add",
                            false,
                        )),
                    )
                    .child(
                        Field::new("budget-add-period", "Period")
                            .when(f.yearly, |d| {
                                d.help(
                                    "A yearly line is one amount for the whole calendar year, for \
                                     costs that come once or twice a year.",
                                )
                            })
                            .child(crate::kit::field::segmented(
                                "budget-add-period",
                                "Period",
                                &[("monthly", "Monthly"), ("yearly", "Yearly")],
                                if f.yearly { "yearly" } else { "monthly" },
                                cx,
                                |p: &mut Self, key, _, cx| {
                                    if let Some(Form::Add(f)) = &mut p.form {
                                        f.yearly = key == "yearly";
                                    }
                                    cx.notify();
                                },
                            )),
                    )
                    .child(Field::new("budget-add-amount", "Amount").child(text_input(
                        "budget-add-amount-input",
                        "Amount",
                        &f.amount,
                    )));
                (
                    Sheet::new("budget-sheet", "Add a category")
                        .context(budget.clone())
                        .child(body),
                    f.error.clone(),
                    "Add line",
                )
            }
            Form::MonthOnly(f) => {
                fields.push(f.amount.focus_handle(cx));
                let name = self.name(&f.category);
                let period = self.period_name();
                (
                    Sheet::new("budget-sheet", format!("{period} only"))
                        .context(name.clone())
                        .child(
                            Field::new(
                                "budget-month-only",
                                format!("Budget for {name} in {period}"),
                            )
                            .help("The regular amount resumes next month.")
                            .child(text_input(
                                "budget-month-only-input",
                                "Amount",
                                &f.amount,
                            )),
                        ),
                    f.error.clone(),
                    "Save",
                )
            }
            Form::Seasonal(f) => {
                let name = self.name(&f.category);
                let mut grid = div().flex().flex_wrap().gap_2();
                for (i, m) in f.months.iter().enumerate() {
                    fields.push(m.focus_handle(cx));
                    let label = values::MONTHS[i];
                    grid = grid.child(div().w(px(118.)).child(
                        Field::new(format!("budget-month-{i}"), label).child(text_input(
                            format!("budget-month-{i}-input"),
                            label,
                            m,
                        )),
                    ));
                }
                (
                    Sheet::new("budget-sheet", "Set amounts by month").context(name.clone()).child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .child(div().text_sm().text_color(hsla(t.text_secondary)).child(format!(
                                "Set a different amount for the months that differ, such as \
                                 heating in winter. A blank month uses {}.",
                                f.base
                            )))
                            .child(grid),
                    ),
                    f.error.clone(),
                    "Save seasonal amounts",
                )
            }
        };
        Some(
            sheet
                .buttons("budget-sheet")
                .focus(&self.sheet_focus)
                .next_on_enter(fields)
                .error(error)
                .save(save, true, busy)
                .on_save(ui::pressed(cx, |p: &mut Self, _, cx| p.save_form(cx)))
                .on_cancel(ui::pressed(cx, |p: &mut Self, w, cx| p.close_form(w, cx)))
                .beside()
                .render(cx)
                .into_any_element(),
        )
    }

    /// The suggested lines of a history start: tick, period and amount for each category.
    fn suggestions(&self, f: &NewForm, cx: &mut Context<Self>) -> AnyElement {
        let t = tokens(cx);
        let suggest = self.data.get("suggest");
        let mut out = div().flex().flex_col().gap_2().child(
            Field::new("budget-lookback", "Typical amounts from the last")
                .help(
                    "Purser suggests a typical month for regular spending and a yearly amount for \
                     spending that happens only a few times a year. Change any amount, or untick a \
                     category, before creating the budget.",
                )
                .child(f.lookback_choice.element(
                    "budget-lookback-choice",
                    "Typical amounts from the last",
                    false,
                )),
        );
        let Some(drafts) = f.drafts.get(&f.lookback) else {
            if let Some(e) = self.data.error("suggest") {
                return out
                    .child(
                        crate::kit::notice::Notice::error(
                            "budget-suggest-error",
                            "Could not load spending history.",
                        )
                        .details(e.to_string()),
                    )
                    .into_any_element();
            }
            return out
                .child(
                    div()
                        .text_sm()
                        .text_color(hsla(t.text_secondary))
                        .child("Loading spending history…"),
                )
                .into_any_element();
        };
        if drafts.is_empty() {
            return out
                .child(div().text_sm().text_color(hsla(t.text_secondary)).child(
                    "No complete months of spending yet, so there is nothing to suggest. Start \
                     blank instead, or come back after a month of activity.",
                ))
                .into_any_element();
        }
        let months = suggest["months"].as_u64().unwrap_or(0);
        let ticked = drafts.iter().filter(|d| d.include).count();
        out = out.child(
            div()
                .text_xs()
                .text_color(hsla(t.text_secondary))
                .child(format!(
                    "{} {ticked} of {} categories ticked.",
                    if months < u64::from(f.lookback) {
                        format!(
                            "Only {} of history so far.",
                            values::plural(months as i64, "complete month", "complete months")
                        )
                    } else {
                        format!("From {months} complete months.")
                    },
                    drafts.len()
                )),
        );
        let mut kind = "";
        for (i, d) in drafts.iter().enumerate() {
            if d.kind != kind {
                kind = if d.kind == "income" {
                    "income"
                } else {
                    "expense"
                };
                out = out.child(
                    div()
                        .pt_1()
                        .text_xs()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(hsla(t.text_secondary))
                        .child(if kind == "income" {
                            "INCOME"
                        } else {
                            "SPENDING"
                        }),
                );
            }
            let name = self.name(&d.category);
            out = out.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .pl(px(8. * d.depth.saturating_sub(2) as f32))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(
                                Checkbox::new(("budget-include", i))
                                    .label(name.clone())
                                    .checked(d.include)
                                    .tab_stop(true)
                                    .on_press(ui::pressed(cx, move |p: &mut Self, _, cx| {
                                        if let Some(Form::New(f)) = &mut p.form
                                            && let Some(d) = f
                                                .drafts
                                                .get_mut(&f.lookback)
                                                .and_then(|v| v.get_mut(i))
                                        {
                                            d.include = !d.include;
                                        }
                                        cx.notify();
                                    })),
                            )
                            .child(
                                div()
                                    .pl(px(24.))
                                    .text_xs()
                                    .text_color(hsla(t.text_secondary))
                                    .truncate()
                                    .child(d.basis.clone()),
                            ),
                    )
                    .child(controls::segmented(
                        &format!("budget-draft-period-{i}"),
                        &[(false, "Monthly"), (true, "Yearly")],
                        d.yearly,
                        controls::chosen(cx, move |p: &mut Self, yearly, _, cx| {
                            if let Some(Form::New(f)) = &mut p.form
                                && let Some(d) =
                                    f.drafts.get_mut(&f.lookback).and_then(|v| v.get_mut(i))
                            {
                                d.yearly = yearly;
                            }
                            cx.notify();
                        }),
                    ))
                    .child(div().w(px(96.)).child(text_input(
                        format!("budget-draft-amount-{i}"),
                        &format!("Amount for {name}"),
                        &d.amount,
                    ))),
            );
        }
        out.into_any_element()
    }
}
