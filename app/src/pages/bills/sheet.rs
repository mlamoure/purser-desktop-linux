//! The schedule form as a side sheet over the page's right side (issue #11: "the schedule form in
//! a side sheet with every web field"). It draws [`ScheduleForm`]; the fields, their order, their
//! words and what blocks saving are the web form's. Keys: Tab moves through the fields, Ctrl+Enter
//! saves, Esc cancels.

use super::send;
use super::widgets::{Choice, Opt, error, field, note, status, tag, text_input};
use crate::appearance::{hsla, tokens};
use crate::bills::api::{self, Account, PayeePreview, SplitLineOut, SplitRow};
use crate::bills::cadence::{Cadence, WEEKDAYS};
use crate::bills::dates::format_date;
use crate::bills::form::{self, LineDraft, ScheduleForm};
use crate::bills::rows::{money, path_leaf_label};
use crate::bills::{Backend, Failure, with_query};
use crate::commands::{Dismiss, Send};
use crate::report;
use crate::ui;
use crate::ui::PressExt as _;
use gpui::{
    App, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement, Render, Role,
    ScrollHandle, SharedString, Task, Window, div, prelude::*, px,
};
use gpui_component::Disableable as _;
use gpui_component::button::ButtonVariants as _;
use gpui_component::checkbox::Checkbox;
use gpui_component::input::{InputEvent, InputState};
use std::collections::HashMap;
use std::time::Duration;

/// The preview asks once typing pauses this long (as the web form).
const PREVIEW_DEBOUNCE: Duration = Duration::from_millis(300);

/// What the sheet tells the page.
#[derive(Clone, Debug)]
pub enum SheetEvent {
    /// Saved: the schedule's id when the server named it.
    Saved {
        created: bool,
    },
    Cancelled,
    /// A request failed in a way the app handles (a revoked grant).
    Failed(Failure),
}

const TEXT_FIELDS: [(&str, &str); 14] = [
    ("payee", "Acme Gym"),
    ("memo", "optional note, e.g. family plan"),
    ("day", ""),
    ("day2", ""),
    ("month", ""),
    ("custom", "FREQ=MONTHLY;BYMONTHDAY=6,20"),
    ("ends_on", "YYYY-MM-DD"),
    ("dtstart", "YYYY-MM-DD"),
    ("amount", "-1500.00"),
    ("within_amount", "5.00"),
    ("within_percent", "2"),
    ("match_days", ""),
    ("later_window", ""),
    ("payee_match_text", "EXAMPLE GYM"),
];

struct LineWidgets {
    category: Choice,
    amount: Entity<InputState>,
    memo: Entity<InputState>,
}

enum Picker {
    Loading,
    Rows(Vec<SplitRow>),
    Failed(String),
}

pub struct ScheduleSheet {
    focus: FocusHandle,
    backend: Backend,
    accounts: Vec<Account>,
    categories: Vec<Account>,
    pub form: ScheduleForm,
    inputs: HashMap<&'static str, Entity<InputState>>,
    choices: HashMap<&'static str, Choice>,
    lines: Vec<LineWidgets>,
    difference_category: Choice,
    saving: bool,
    error: Option<String>,
    picker: Option<Picker>,
    preview: Option<Result<PayeePreview, String>>,
    preview_task: Option<Task<()>>,
    pending_lines: Option<Vec<LineDraft>>,
    scroll: ScrollHandle,
}

impl EventEmitter<SheetEvent> for ScheduleSheet {}

impl ScheduleSheet {
    pub fn new(
        form: ScheduleForm,
        backend: Backend,
        accounts: Vec<Account>,
        categories: Vec<Account>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut inputs = HashMap::new();
        for (key, placeholder) in TEXT_FIELDS {
            let value = form.get(key);
            let input = cx.new(|cx| {
                let mut s = InputState::new(window, cx);
                if !placeholder.is_empty() {
                    s = s.placeholder(placeholder);
                }
                s.set_value(value, window, cx);
                s
            });
            cx.subscribe_in(
                &input,
                window,
                move |this, input, ev: &InputEvent, _, cx| {
                    if let InputEvent::Change = ev {
                        let v = input.read(cx).value().to_string();
                        this.set(key, &v, cx);
                    }
                },
            )
            .detach();
            inputs.insert(key, input);
        }
        let mut choices = HashMap::new();
        for key in [
            "account",
            "target",
            "cadence",
            "weekday",
            "ends",
            "date_type",
            "amount_type",
            "estimate_basis",
            "payment_amount",
            "later_estimate",
            "amount_match",
            "payee_match",
            "on_difference",
        ] {
            let searchable = matches!(key, "account" | "target");
            let value = if key == "on_difference" {
                form.lines.on_difference.clone()
            } else {
                form.get(key)
            };
            let c = Choice::new(
                Vec::new(),
                &value,
                searchable,
                window,
                cx,
                move |this: &mut Self, v, _, cx| this.set(key, &v, cx),
            );
            choices.insert(key, c);
        }
        let difference_category = Choice::new(
            Vec::new(),
            &form.lines.difference_target,
            true,
            window,
            cx,
            |this: &mut Self, v, _, cx| {
                this.form.lines.difference_target = v;
                cx.notify();
            },
        );
        let mut this = ScheduleSheet {
            focus: cx.focus_handle().tab_stop(false),
            backend,
            accounts,
            categories,
            form,
            inputs,
            choices,
            lines: Vec::new(),
            difference_category,
            saving: false,
            error: None,
            picker: None,
            preview: None,
            preview_task: None,
            pending_lines: None,
            scroll: ScrollHandle::new(),
        };
        this.rebuild_lines(window, cx);
        if this.form.advanced {
            this.load_preview(false, cx);
        }
        this
    }

    /// Put the keyboard focus on the first field (the account, or the category on an edit).
    pub fn focus_first(&self, window: &mut Window, cx: &mut App) {
        let key = if self.form.existing.is_some() {
            "target"
        } else {
            "account"
        };
        if let Some(c) = self.choices.get(key) {
            c.state.update(cx, |s, cx| s.focus(window, cx));
        }
    }

    /// Set a field as typing or choosing does (the walkthroughs use it for the choices).
    pub fn set(&mut self, key: &str, value: &str, cx: &mut Context<Self>) {
        match key {
            "on_difference" => self.form.lines.set_on_difference(value),
            k if ScheduleForm::is_key(k) => self.form.set(k, value),
            _ => return,
        }
        if matches!(key, "payee_match" | "payee_match_text" | "account") && self.form.advanced {
            self.load_preview(key == "payee_match_text", cx);
        }
        cx.notify();
    }

    /// Type into a text field (tests and the suite reach the same handler as typing).
    pub fn input(&self, key: &str) -> Option<&Entity<InputState>> {
        self.inputs.get(key)
    }

    // ---- lines -----------------------------------------------------------------------------

    fn rebuild_lines(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.lines = (0..self.form.lines.lines.len())
            .map(|i| {
                let l = self.form.lines.lines[i].clone();
                let category = Choice::new(
                    Vec::new(),
                    &l.category,
                    true,
                    window,
                    cx,
                    move |this: &mut Self, v, _, cx| {
                        if let Some(line) = this.form.lines.lines.get_mut(i) {
                            line.takes_difference = !v.starts_with('[') && line.takes_difference;
                            line.category = v;
                        }
                        let lines = this.form.lines.lines.clone();
                        this.form.lines.set_lines(lines);
                        cx.notify();
                    },
                );
                let text = |value: String, cx: &mut Context<Self>, window: &mut Window| {
                    cx.new(|cx| {
                        let mut s = InputState::new(window, cx);
                        s.set_value(value, window, cx);
                        s
                    })
                };
                let amount = text(l.amount.clone(), cx, window);
                let memo = text(l.memo.clone(), cx, window);
                cx.subscribe_in(
                    &amount,
                    window,
                    move |this, input, ev: &InputEvent, _, cx| {
                        if let InputEvent::Change = ev
                            && let Some(line) = this.form.lines.lines.get_mut(i)
                        {
                            line.amount = input.read(cx).value().to_string();
                            cx.notify();
                        }
                    },
                )
                .detach();
                cx.subscribe_in(&memo, window, move |this, input, ev: &InputEvent, _, cx| {
                    if let InputEvent::Change = ev
                        && let Some(line) = this.form.lines.lines.get_mut(i)
                    {
                        line.memo = input.read(cx).value().to_string();
                        cx.notify();
                    }
                })
                .detach();
                LineWidgets {
                    category,
                    amount,
                    memo,
                }
            })
            .collect();
    }

    fn set_lines(&mut self, lines: Vec<LineDraft>, window: &mut Window, cx: &mut Context<Self>) {
        self.form.lines.set_lines(lines);
        self.rebuild_lines(window, cx);
        cx.notify();
    }

    fn open_lines(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.form.open_lines();
        self.rebuild_lines(window, cx);
        cx.notify();
    }

    fn pick_lines(&mut self, cx: &mut Context<Self>) {
        if self.picker.is_some() {
            self.picker = None;
            cx.notify();
            return;
        }
        self.picker = Some(Picker::Loading);
        let payee = self.form.get("payee");
        let account = self.form.get("account");
        let mut q = vec![("account", account.as_str()), ("limit", "50")];
        if !payee.trim().is_empty() {
            q.push(("payee", payee.as_str()));
        }
        let path = with_query("/transactions", &q);
        send(
            self,
            self.backend.clone(),
            "GET",
            path,
            None,
            cx,
            |this, r, cx| {
                this.picker = Some(match r {
                    Ok(v) => Picker::Rows(
                        api::list::<SplitRow>(&v)
                            .unwrap_or_default()
                            .into_iter()
                            .filter(|t| t.split_lines.unwrap_or(0) > 0)
                            .collect(),
                    ),
                    Err(e) => Picker::Failed(e.words),
                });
                cx.notify();
            },
        );
        cx.notify();
    }

    fn use_transaction(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        let _ = window;
        send(
            self,
            self.backend.clone(),
            "GET",
            format!("/transactions/{id}"),
            None,
            cx,
            move |this, r, cx| {
                let lines: Option<Vec<SplitLineOut>> = r.ok().and_then(|v| {
                    serde_json::from_value(v.get("split")?.get("lines")?.clone()).ok()
                });
                match lines {
                    Some(lines) => {
                        let drafts = lines
                            .into_iter()
                            .map(|l| LineDraft {
                                category: l.target,
                                amount: l.amount,
                                memo: l.memo.unwrap_or_default(),
                                takes_difference: l.takes_difference,
                                from_loan_terms: false,
                            })
                            .collect();
                        this.picker = None;
                        // Applied at the next draw, which has the window the inputs need.
                        this.pending_lines = Some(drafts);
                    }
                    None => {
                        this.picker = Some(Picker::Failed(
                            "That transaction is no longer a split.".into(),
                        ))
                    }
                }
                cx.notify();
            },
        );
    }

    // ---- payee-match preview ---------------------------------------------------------------

    fn load_preview(&mut self, debounce: bool, cx: &mut Context<Self>) {
        let account = self.form.get("account");
        let account_id = self
            .accounts
            .iter()
            .find(|a| a.path == account)
            .map(|a| a.id.clone())
            .unwrap_or(account);
        if account_id.is_empty() {
            return;
        }
        let mode = self.form.get("payee_match");
        let text = self.form.get("payee_match_text").trim().to_string();
        let mut q = vec![("account", account_id.as_str()), ("mode", mode.as_str())];
        if mode != "automatic" && !text.is_empty() {
            q.push(("text", text.as_str()));
        }
        let path = with_query("/schedules/payee-match-preview", &q);
        let backend = self.backend.clone();
        self.preview_task = Some(cx.spawn(async move |this, cx| {
            if debounce {
                cx.background_executor().timer(PREVIEW_DEBOUNCE).await;
            }
            this.update(cx, |this, cx| {
                send(this, backend, "GET", path, None, cx, |this, r, cx| {
                    this.preview = Some(match r {
                        Ok(v) => serde_json::from_value(v).map_err(|e| e.to_string()),
                        Err(e) => Err(e.words),
                    });
                    cx.notify();
                });
            })
            .ok();
        }));
    }

    // ---- save ------------------------------------------------------------------------------

    pub fn save(&mut self, cx: &mut Context<Self>) {
        if self.saving || !self.form.can_save() {
            return;
        }
        self.saving = true;
        self.error = None;
        let (method, path, body) = self.form.request(&self.accounts);
        let created = self.form.existing.is_none();
        send(
            self,
            self.backend.clone(),
            method,
            path.clone(),
            Some(body),
            cx,
            move |this, r, cx| {
                this.saving = false;
                report::event(
                    cx,
                    "bills_saved",
                    serde_json::json!({"method": method, "ok": r.is_ok(),
                    "id": r.as_ref().ok().and_then(|v| v.get("id")).cloned(),
                    "error": r.as_ref().err().map(|e| e.words.clone())}),
                );
                match r {
                    Ok(_) => cx.emit(SheetEvent::Saved { created }),
                    Err(e) => {
                        this.error = Some(e.words.clone());
                        if e.net.is_some() {
                            cx.emit(SheetEvent::Failed(e));
                        }
                    }
                }
                cx.notify();
            },
        );
        cx.notify();
    }

    pub fn cancel(&mut self, cx: &mut Context<Self>) {
        cx.emit(SheetEvent::Cancelled);
    }

    // ---- options ---------------------------------------------------------------------------

    fn open_accounts(&self) -> impl Iterator<Item = &Account> {
        self.accounts
            .iter()
            .filter(|a| !a.is_virtual && a.closed_at.is_none())
    }

    /// A category's words: its name under its parents below the root ("Housing › Rent").
    fn category_label(&self, path: &str) -> String {
        let parts: Vec<&str> = path.split('.').collect();
        if parts.len() <= 2 {
            return crate::bills::rows::category_name(&self.categories, path);
        }
        (1..parts.len())
            .map(|i| {
                let p = parts[..=i].join(".");
                crate::bills::rows::category_name(&self.categories, &p)
            })
            .collect::<Vec<_>>()
            .join(" › ")
    }

    /// "Category, or transfer to": the categories, then the transfer targets ("Transfer to X",
    /// or "Transfer from X" for money in).
    fn target_options(&self, value: &str, transfers: bool, credit: bool) -> Vec<Opt> {
        let account = self.form.get("account");
        let transfer_words = |name: &str| {
            if credit {
                format!("Transfer from {name}")
            } else {
                format!("Transfer to {name}")
            }
        };
        let mut out = Vec::new();
        if value.is_empty() {
            out.push(Opt::new("", "—"));
        }
        for c in &self.categories {
            out.push(Opt::new(c.path.clone(), self.category_label(&c.path)));
        }
        if transfers {
            for a in self
                .accounts
                .iter()
                .filter(|a| a.closed_at.is_none() && !a.is_virtual && a.path != account)
            {
                out.push(Opt::new(format!("[{}]", a.path), transfer_words(&a.name)));
            }
        }
        if !value.is_empty() && !out.iter().any(|o| o.value == value) {
            let label = if value.starts_with('[') && value.ends_with(']') {
                transfer_words(&path_leaf_label(&value[1..value.len() - 1]))
            } else {
                path_leaf_label(value)
            };
            out.insert(0, Opt::new(value, label));
        }
        out
    }

    fn sync_choices(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let credit = self.form.credit();
        let transfer = self.form.is_transfer();
        let mut wanted: Vec<(&'static str, Vec<Opt>, String)> = vec![
            (
                "account",
                self.open_accounts()
                    .map(|a| Opt::new(a.path.clone(), a.name.clone()))
                    .collect(),
                self.form.get("account"),
            ),
            (
                "target",
                self.target_options(&self.form.get("target"), true, credit),
                self.form.get("target"),
            ),
            (
                "cadence",
                Cadence::ALL
                    .iter()
                    .map(|c| Opt::new(c.key(), c.label()))
                    .collect(),
                self.form.get("cadence"),
            ),
            (
                "weekday",
                WEEKDAYS.iter().map(|(k, l)| Opt::new(*k, *l)).collect(),
                self.form.get("weekday"),
            ),
            ("ends", Opt::list(form::ENDS), self.form.get("ends")),
            (
                "date_type",
                Opt::list(form::DATE_TYPES),
                self.form.get("date_type"),
            ),
            (
                "amount_type",
                Opt::list(form::AMOUNT_TYPES),
                self.form.get("amount_type"),
            ),
            (
                "payment_amount",
                Opt::list(form::PAYMENT_AMOUNTS),
                self.form.get("payment_amount"),
            ),
            (
                "later_estimate",
                Opt::list(form::LATER_ESTIMATES),
                self.form.get("later_estimate"),
            ),
            (
                "amount_match",
                Opt::list(form::AMOUNT_MATCHES),
                self.form.get("amount_match"),
            ),
            (
                "payee_match",
                Opt::list(form::PAYEE_MATCHES),
                self.form.get("payee_match"),
            ),
            (
                "on_difference",
                Opt::list(form::ON_DIFFERENCE),
                self.form.lines.on_difference.clone(),
            ),
        ];
        let mut bases = Opt::list(form::ESTIMATE_BASES);
        if transfer {
            bases.push(Opt::new(
                form::COUNTERPARTY_BASIS.0,
                form::COUNTERPARTY_BASIS.1,
            ));
        }
        wanted.push(("estimate_basis", bases, self.form.get("estimate_basis")));
        for (key, options, value) in wanted {
            if let Some(c) = self.choices.get_mut(key) {
                c.sync(options, &value, window, cx);
            }
        }
        let diff_value = self.form.lines.difference_target.clone();
        let diff_credit = credit;
        let diff_options = self.target_options(&diff_value, false, diff_credit);
        self.difference_category
            .sync(diff_options, &diff_value, window, cx);
        for i in 0..self.lines.len() {
            let Some(l) = self.form.lines.lines.get(i).cloned() else {
                continue;
            };
            let options =
                self.target_options(&l.category, true, crate::bills::rows::sign(&l.amount) > 0);
            self.lines[i]
                .category
                .sync(options, &l.category, window, cx);
        }
    }

    // ---- drawing -------------------------------------------------------------------------------

    fn choice(&self, key: &'static str, label: &str, disabled: bool) -> impl IntoElement {
        let c = &self.choices[key];
        tag(
            format!("bills-form-{key}"),
            c.element(format!("bills-form-{key}"), label, disabled),
        )
        .w_full()
    }

    fn text(&self, key: &'static str, label: &str) -> impl IntoElement {
        text_input(format!("bills-form-{key}"), label, &self.inputs[key])
    }

    fn lines_section(&self, window: &Window, cx: &mut Context<Self>) -> gpui::AnyElement {
        let t = tokens(cx);
        if !self.form.lines_open {
            return tag(
                "bills-form-split",
                ui::button("bills-form-split", "Split into lines…")
                    .on_press(ui::pressed(cx, |this, w, cx| this.open_lines(w, cx))),
            )
            .into_any_element();
        }
        let _ = window;
        let lines = &self.form.lines;
        let loan_targets: Vec<String> = self
            .accounts
            .iter()
            .filter(|a| a.account_type == "loan")
            .map(|a| format!("[{}]", a.path))
            .collect();
        let has_loan_line = lines
            .lines
            .iter()
            .any(|l| loan_targets.contains(&l.category));
        let mut col = div()
            .id("bills-form-lines")
            .role(Role::Group)
            .aria_label("Lines")
            .flex()
            .flex_col()
            .gap_2()
            .p_2()
            .rounded_md()
            .border_1()
            .border_color(hsla(t.border))
            .child(ui::section_label("Lines", cx))
            .child(note(form::LINES_HELP, cx))
            .when(lines.lines.iter().any(|l| l.from_loan_terms), |d| {
                d.child(note(form::LOAN_HELP, cx))
            });
        for (i, (l, w)) in lines.lines.iter().zip(&self.lines).enumerate() {
            let n = i + 1;
            let show_loan = l.from_loan_terms
                || (has_loan_line
                    && !l.category.is_empty()
                    && (!l.category.starts_with('[') || loan_targets.contains(&l.category)));
            let show_diff = lines.on_difference == "line"
                && !l.category.is_empty()
                && !l.category.starts_with('[');
            let loan_checked = l.from_loan_terms;
            let diff_checked = l.takes_difference;
            col = col.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        tag(
                            format!("bills-line-{i}-category"),
                            w.category.element(
                                format!("bills-line-{i}-category"),
                                &format!("Line {n} category or account"),
                                false,
                            ),
                        )
                        .w_full(),
                    )
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .child(
                                text_input(
                                    format!("bills-line-{i}-amount"),
                                    &format!("Line {n} amount"),
                                    &w.amount,
                                )
                                .flex_1(),
                            )
                            .child(
                                text_input(
                                    format!("bills-line-{i}-memo"),
                                    &format!("Line {n} memo"),
                                    &w.memo,
                                )
                                .flex_1(),
                            )
                            .child(tag(
                                format!("bills-line-{i}-remove"),
                                ui::button(format!("bills-line-{i}-remove"), "✕")
                                    .accessibility_label(format!("Remove line {n}"))
                                    .on_press(ui::pressed(cx, move |this, w, cx| {
                                        let mut next = this.form.lines.lines.clone();
                                        if i < next.len() {
                                            next.remove(i);
                                        }
                                        this.set_lines(next, w, cx);
                                    })),
                            )),
                    )
                    .when(show_loan, |d| {
                        d.child(
                            Checkbox::new(("bills-line-loan", i))
                                .label("From the loan's terms")
                                .accessibility_label(format!("Line {n} from the loan's terms"))
                                .checked(loan_checked)
                                .on_press(ui::pressed(cx, move |this, _, cx| {
                                    if let Some(l) = this.form.lines.lines.get_mut(i) {
                                        l.from_loan_terms = !l.from_loan_terms;
                                    }
                                    cx.notify();
                                })),
                        )
                    })
                    .when(show_diff, |d| {
                        d.child(
                            Checkbox::new(("bills-line-diff", i))
                                .label("Takes any difference")
                                .accessibility_label(format!("Line {n} takes any difference"))
                                .checked(diff_checked)
                                .on_press(ui::pressed(cx, move |this, _, cx| {
                                    let on = !this
                                        .form
                                        .lines
                                        .lines
                                        .get(i)
                                        .is_some_and(|l| l.takes_difference);
                                    this.form.lines.mark_difference(i, on);
                                    cx.notify();
                                })),
                        )
                    }),
            );
        }
        col = col.child(
            div()
                .flex()
                .flex_wrap()
                .gap_2()
                .child(tag(
                    "bills-line-add",
                    ui::button("bills-line-add", "Add line").on_press(ui::pressed(
                        cx,
                        |this, w, cx| {
                            let mut next = this.form.lines.lines.clone();
                            next.push(LineDraft::default());
                            this.set_lines(next, w, cx);
                        },
                    )),
                ))
                .child(tag(
                    "bills-line-pick",
                    ui::button("bills-line-pick", "Use a transaction's lines…")
                        .on_press(ui::pressed(cx, |this, _, cx| this.pick_lines(cx))),
                ))
                .when(!lines.lines.is_empty(), |d| {
                    d.child(tag(
                        "bills-line-clear",
                        ui::button("bills-line-clear", "Remove all lines")
                            .on_press(ui::pressed(cx, |this, w, cx| {
                                this.set_lines(Vec::new(), w, cx)
                            })),
                    ))
                }),
        );
        if let Some(p) = &self.picker {
            let account_name = self
                .accounts
                .iter()
                .find(|a| a.path == self.form.get("account"))
                .map(|a| a.name.clone())
                .unwrap_or_default();
            let payee = self.form.get("payee");
            col = col.child(match p {
                Picker::Loading => note("Looking for splits…", cx).into_any_element(),
                Picker::Failed(e) => error("bills-line-pick-error", e.clone(), cx),
                Picker::Rows(rows) if rows.is_empty() => note(
                    format!(
                        "No split transactions{} on {account_name} yet.",
                        if payee.trim().is_empty() {
                            String::new()
                        } else {
                            format!(" from {payee}")
                        }
                    ),
                    cx,
                )
                .into_any_element(),
                Picker::Rows(rows) => div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .children(rows.iter().enumerate().map(|(ix, r)| {
                        let id = r.id.clone();
                        let words = format!(
                            "{} · {} · {} lines",
                            format_date(Some(&r.date)),
                            money(r.amount.as_deref()),
                            r.split_lines.unwrap_or(0)
                        );
                        tag(
                            format!("bills-line-pick-{ix}"),
                            ui::button(format!("bills-line-pick-{ix}"), words).on_press(
                                ui::pressed(cx, move |this, w, cx| {
                                    this.use_transaction(id.clone(), w, cx)
                                }),
                            ),
                        )
                    }))
                    .into_any_element(),
            });
        }
        if !lines.lines.is_empty() {
            let amount_type = self.form.get("amount_type");
            col = col
                .child(status(
                    "bills-lines-total",
                    lines.total_words(&self.form.get("amount"), amount_type == "estimated"),
                    cx,
                ))
                .child(field(
                    "When the amount differs",
                    self.choice("on_difference", "When the amount differs", false),
                    None,
                    cx,
                ))
                .when(lines.on_difference == "line", |d| {
                    d.child(note(form::LINE_DIFFERENCE_HELP, cx))
                })
                .when(lines.on_difference == "category", |d| {
                    d.child(field(
                        "Category for the difference",
                        tag(
                            "bills-form-difference-category",
                            self.difference_category.element(
                                "bills-form-difference-category",
                                "Category for the difference",
                                false,
                            ),
                        )
                        .w_full(),
                        None,
                        cx,
                    ))
                })
                .when(lines.on_difference == "ask", |d| {
                    d.child(note(form::ASK_DIFFERENCE_HELP, cx))
                });
        }
        if let Some(p) = lines.problem() {
            col = col.child(error("bills-lines-problem", p, cx));
        }
        col.into_any_element()
    }

    fn advanced_section(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let t = tokens(cx);
        let open = self.form.advanced;
        let mut col = div().flex().flex_col().gap_2().child(tag(
            "bills-form-advanced",
            ui::button(
                "bills-form-advanced",
                if open { "▾ Advanced" } else { "▸ Advanced" },
            )
            .accessibility_label(if open {
                "Advanced, expanded"
            } else {
                "Advanced, collapsed"
            })
            .on_press(ui::pressed(cx, |this, _, cx| {
                this.form.advanced = !this.form.advanced;
                if this.form.advanced {
                    this.load_preview(false, cx);
                }
                cx.notify();
            })),
        ));
        if !open {
            return col.into_any_element();
        }
        col = col
            .child(field(
                "Match the bank's payee",
                self.choice("payee_match", "Match the bank's payee", false),
                None,
                cx,
            ))
            .when(self.form.payee_rule(), |d| {
                d.child(field(
                    "Bank payee text (required)",
                    self.text("payee_match_text", "Bank payee text (required)"),
                    None,
                    cx,
                ))
            })
            .child(note(form::PAYEE_MATCH_HELP, cx));
        let mut preview = div()
            .id("bills-form-preview")
            .role(Role::Group)
            .aria_label("Recent bank descriptions on this account")
            .flex()
            .flex_col()
            .gap_1()
            .p_2()
            .rounded_md()
            .border_1()
            .border_color(hsla(t.border))
            .child(ui::section_label(
                "Recent bank descriptions on this account",
                cx,
            ));
        match &self.preview {
            None => {
                preview = preview.child(status(
                    "bills-preview-status",
                    "Loading the bank descriptions…",
                    cx,
                ))
            }
            Some(Err(e)) => {
                preview = preview.child(error(
                    "bills-preview-error",
                    format!("Could not load the bank descriptions: {e}"),
                    cx,
                ))
            }
            Some(Ok(p)) => {
                if p.rows.is_empty() {
                    preview = preview.child(note("No recent bank rows on this account.", cx));
                }
                if p.rows.iter().any(|r| r.matches.is_some()) {
                    preview = preview.child(status(
                        "bills-preview-status",
                        format!(
                            "The rule takes {} of the {} recent bank {}.",
                            p.matched,
                            p.scanned,
                            if p.scanned == 1 { "row" } else { "rows" }
                        ),
                        cx,
                    ));
                }
                for (ix, r) in p.rows.iter().enumerate() {
                    let name = r
                        .payee
                        .clone()
                        .or_else(|| r.description.clone())
                        .unwrap_or_else(|| "no description".into());
                    let extra = match (&r.payee, &r.description) {
                        (Some(p), Some(d)) if d != p => Some(d.clone()),
                        _ => None,
                    };
                    let count = if r.count == 1 {
                        "1 row".to_string()
                    } else {
                        format!("{} rows", r.count)
                    };
                    let when = format!("last {} · {count}", format_date(Some(&r.last_date)));
                    let verdict = match r.matches {
                        Some(true) => ", matches",
                        Some(false) => ", does not match",
                        None => "",
                    };
                    let spoken = format!(
                        "{name}{}, {when}{verdict}",
                        extra
                            .as_deref()
                            .map(|e| format!(", {e}"))
                            .unwrap_or_default()
                    );
                    let dim = r.matches == Some(false);
                    preview = preview.child(
                        div()
                            .id(("bills-preview-row", ix))
                            .role(Role::ListItem)
                            .aria_label(spoken)
                            .flex()
                            .flex_wrap()
                            .gap_x_2()
                            .text_xs()
                            .when(dim, |d| d.text_color(hsla(t.text_secondary)))
                            .child(div().font_weight(gpui::FontWeight::MEDIUM).child(name))
                            .children(extra)
                            .child(div().text_color(hsla(t.text_secondary)).child(when))
                            .when(r.matches == Some(true), |d| {
                                d.child(super::widgets::badge("matches", t.accent, cx))
                            }),
                    );
                }
            }
        }
        col.child(preview).into_any_element()
    }
}

impl Focusable for ScheduleSheet {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for ScheduleSheet {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(lines) = self.pending_lines.take() {
            self.set_lines(lines, window, cx);
        }
        self.sync_choices(window, cx);
        let t = tokens(cx);
        let f = &self.form;
        let title = f.title();
        let cadence = f.cadence();
        let once = f.once();
        let transfer = f.is_transfer();
        let card = f.card(&self.accounts).cloned();
        let estimated = f.get("amount_type") == "estimated";
        let within = f.get("amount_match") == "within";
        let ends_on = f.get("ends") == "on";
        let payment = f.get("payment_amount");
        let later = f.get("later_estimate");
        let existing = f.existing.is_some();
        let auto_enter = f.get("auto_enter") == "true";
        let can_save = f.can_save() && !self.saving;
        let problems = f.problems();
        let summary = f.summary();

        let mut body = div()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                ui::heading("bills-form-title", 2, title.clone())
                    .text_lg()
                    .font_weight(gpui::FontWeight::BOLD),
            )
            .child(field(
                "Account",
                self.choice("account", "Account", existing),
                None,
                cx,
            ))
            .child(field(
                "Category, or transfer to",
                self.choice("target", "Category, or transfer to", false),
                Some(form::TRANSFER_HELP),
                cx,
            ))
            .when(!transfer, |d| {
                d.child(field("Payee", self.text("payee", "Payee"), None, cx))
            })
            .child(field("Memo", self.text("memo", "Memo"), None, cx));
        if !transfer {
            body = body.child(self.lines_section(window, cx));
        }
        body = body
            .child(field(
                "Repeats",
                self.choice("cadence", "Repeats", false),
                None,
                cx,
            ))
            .when(
                matches!(cadence, Cadence::Weekly | Cadence::Biweekly),
                |d| {
                    d.child(field(
                        "Weekday",
                        self.choice("weekday", "Weekday", false),
                        None,
                        cx,
                    ))
                },
            )
            .when(
                matches!(
                    cadence,
                    Cadence::Monthly | Cadence::Quarterly | Cadence::Yearly | Cadence::Semimonthly
                ),
                |d| {
                    let label = if cadence == Cadence::Semimonthly {
                        "First day of month"
                    } else {
                        "Day of month (1–28)"
                    };
                    d.child(field(label, self.text("day", label), None, cx))
                },
            )
            .when(cadence == Cadence::Semimonthly, |d| {
                d.child(field(
                    "Second day of month",
                    self.text("day2", "Second day of month"),
                    None,
                    cx,
                ))
            })
            .when(cadence == Cadence::Yearly, |d| {
                d.child(field(
                    "Month (1–12)",
                    self.text("month", "Month (1–12)"),
                    None,
                    cx,
                ))
            })
            .when(cadence == Cadence::Custom, |d| {
                d.child(field(
                    "Rule (RFC 5545 RRULE)",
                    self.text("custom", "Rule (RFC 5545 RRULE)"),
                    None,
                    cx,
                ))
            })
            .when(!once, |d| {
                d.child(field("Ends", self.choice("ends", "Ends", false), None, cx))
                    .when(ends_on, |d| {
                        d.child(field(
                            "Last date",
                            self.text("ends_on", "Last date"),
                            Some(form::ENDS_HELP),
                            cx,
                        ))
                    })
            })
            .child(field(
                "Date certainty",
                self.choice("date_type", "Date certainty", false),
                None,
                cx,
            ))
            .child(field(
                if once { "On" } else { "Starts from" },
                self.text("dtstart", if once { "On" } else { "Starts from" }),
                (!once).then_some(form::START_HELP),
                cx,
            ))
            .child(
                Checkbox::new("bills-form-auto-enter")
                    .label("Enter automatically on the due date")
                    .accessibility_label("Enter automatically on the due date")
                    .checked(auto_enter)
                    .on_press(ui::pressed(cx, |this, _, cx| {
                        let on = this.form.get("auto_enter") != "true";

                        this.set("auto_enter", if on { "true" } else { "false" }, cx)
                    })),
            )
            .child(field(
                "Amount",
                self.choice("amount_type", "Amount", false),
                None,
                cx,
            ))
            .when(estimated, |d| {
                d.child(field(
                    "Estimate basis",
                    self.choice("estimate_basis", "Estimate basis", false),
                    None,
                    cx,
                ))
            });
        if let Some(card) = &card {
            let help = match card.statement_close_day {
                Some(day) => format!("Sized from the statement that closes on day {day}."),
                None => "Set the card's statement closing day for this to take effect.".into(),
            };
            body = body
                .child(field(
                    "Card payment",
                    self.choice("payment_amount", "Card payment", false),
                    Some(&help),
                    cx,
                ))
                .when(!payment.is_empty(), |d| {
                    d.child(field(
                        "Later payments",
                        self.choice("later_estimate", "Later payments", false),
                        None,
                        cx,
                    ))
                    .when(later != "fixed", |d| {
                        d.child(field(
                            "Statements to average",
                            self.text("later_window", "Statements to average"),
                            None,
                            cx,
                        ))
                    })
                });
        }
        let amount_label = if estimated {
            "Fallback amount"
        } else {
            "Amount (negative = money out)"
        };
        body = body
            .child(field(
                amount_label,
                self.text("amount", amount_label),
                None,
                cx,
            ))
            .child(field(
                "Amount may differ",
                self.choice("amount_match", "Amount may differ", false),
                None,
                cx,
            ))
            .when(within, |d| {
                d.child(
                    div()
                        .flex()
                        .gap_2()
                        .child(
                            field(
                                "Within amount",
                                self.text("within_amount", "Within amount"),
                                None,
                                cx,
                            )
                            .flex_1(),
                        )
                        .child(
                            field(
                                "or percent",
                                self.text("within_percent", "or percent"),
                                None,
                                cx,
                            )
                            .flex_1(),
                        ),
                )
            })
            .child(field(
                "Dates within (days)",
                self.text("match_days", "Dates within (days)"),
                Some(form::AMOUNT_MATCH_HELP),
                cx,
            ))
            .child(self.advanced_section(cx));
        let footer = div()
            .flex()
            .flex_col()
            .gap_1()
            .p_3()
            .border_t_1()
            .border_color(hsla(t.border))
            .child(status("bills-form-summary", summary, cx))
            .children(problems.into_iter().map(|p| note(p, cx)))
            .when_some(self.error.clone(), |d, e| {
                d.child(error("bills-form-error", e, cx))
            })
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(tag(
                        "bills-form-save",
                        // A new element id when it becomes enabled: assistive technology fixes
                        // an object's interfaces when it first sees it, so a button first drawn
                        // disabled would never offer its click action (Orca could not press it).
                        ui::button(
                            if can_save {
                                "bills-form-save"
                            } else {
                                "bills-form-save-off"
                            },
                            if existing { "Save" } else { "Create" },
                        )
                        .primary()
                        .disabled(!can_save)
                        .tooltip("Ctrl+Enter")
                        .on_press(ui::pressed(cx, |this, _, cx| this.save(cx))),
                    ))
                    .child(tag(
                        "bills-form-cancel",
                        ui::button("bills-form-cancel", "Cancel")
                            .tooltip("Esc")
                            .on_press(ui::pressed(cx, |this, _, cx| this.cancel(cx))),
                    )),
            );

        let label: SharedString = title.into();
        div()
            .id("bills-sheet")
            .role(Role::Dialog)
            .aria_label(label)
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &Dismiss, _, cx| this.cancel(cx)))
            .on_action(cx.listener(|this, _: &Send, _, cx| this.save(cx)))
            .h_full()
            .w(px(440.0))
            .flex_shrink_0()
            .bg(hsla(t.raised))
            .border_l_1()
            .border_color(hsla(t.border))
            .flex()
            .flex_col()
            .child(
                div()
                    .id("bills-sheet-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .p_4()
                    .child(body),
            )
            .child(footer)
    }
}
