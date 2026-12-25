//! The schedule form as a side sheet over the page's right side (issue #11: "the schedule form in
//! a side sheet with every web field"). It draws [`ScheduleForm`]; the fields, their order, their
//! words and what blocks saving are the web form's (purser#1622): what it is, when it happens, and
//! how Purser matches it to a transaction, with the account's recent bank transactions held to
//! the three criteria as the person types. Keys: Tab moves through the fields, Ctrl+Enter saves,
//! Esc cancels.

use super::send;
use super::widgets::{Choice, Opt, badge, error, field, note, status, tag, text_input};
use crate::appearance::{hsla, tokens};
use crate::bills::api::{self, Account, BankText, MatchPreview, SplitLineOut, SplitRow};
use crate::bills::cadence::{Cadence, WEEKDAYS};
use crate::bills::dates::format_date;
use crate::bills::form::{self, LineDraft, ScheduleForm};
use crate::bills::rows::path_leaf_label;
use crate::bills::{Backend, Failure, with_query};
use crate::commands::{
    SelectFirst, SelectLast, SelectNext, SelectPageDown, SelectPageUp, SelectPrev,
};
use crate::kit::controls;
use crate::kit::date_field::{DateField, DateFieldEvent};
use crate::kit::payee_field::PayeeField;
use crate::kit::sheet::{self, Sheet};
use crate::kit::table::{Column, Row, Table, moved};
use crate::kit::values;
use crate::net::NetError;
use crate::report;
use crate::ui;
use crate::ui::PressExt as _;
use gpui::{
    App, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement, Render, Role,
    ScrollHandle, Task, Window, div, prelude::*, px, rems,
};
use gpui_component::Disableable as _;
use gpui_component::checkbox::Checkbox;
use gpui_component::input::{InputEvent, InputState};
use std::collections::HashMap;
use std::time::Duration;

/// The preview asks once typing pauses this long (as the web form).
const PREVIEW_DEBOUNCE: Duration = Duration::from_millis(300);

/// The sheet is wider than the kit's where the page has room for its list beside it: its preview
/// is a table of four columns.
const WIDEST: f32 = 640.0;
/// What the page's list keeps for itself, its amounts and dates whole.
const LIST: f32 = 680.0;
/// From this width on the preview's verdict has a column of its own; under it, it goes below the
/// bank text.
const VERDICT_COLUMN: f32 = 560.0;

/// The page's width as it was last drawn, which the sheet shares.
pub type Room = std::rc::Rc<std::cell::Cell<gpui::Pixels>>;

/// How wide the sheet is on a page `room` wide.
pub fn width_in(room: gpui::Pixels) -> gpui::Pixels {
    (room - px(LIST)).clamp(px(sheet::WIDTH), px(WIDEST))
}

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

const TEXT_FIELDS: [(&str, &str); 11] = [
    ("payee", "Acme Gym"),
    ("memo", "optional note, e.g. family plan"),
    ("day", ""),
    ("day2", ""),
    ("month", ""),
    ("custom", "FREQ=MONTHLY;BYMONTHDAY=6,20"),
    ("amount", "-1500.00"),
    ("within_amount", "5.00"),
    ("within_percent", "2"),
    ("later_window", ""),
    ("exact_text", "ACME GYM 0042 AUTOPAY"),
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
    room: Room,
    focus: FocusHandle,
    backend: Backend,
    accounts: Vec<Account>,
    categories: Vec<Account>,
    pub form: ScheduleForm,
    inputs: HashMap<&'static str, Entity<InputState>>,
    /// The payee, over its input: it completes from the ledger's payees (server #1591).
    payee: PayeeField,
    /// Starts from (or On) and Last date: date fields (issue #81, L78).
    dates: HashMap<&'static str, Entity<DateField>>,
    choices: HashMap<&'static str, Choice>,
    lines: Vec<LineWidgets>,
    difference_category: Choice,
    saving: bool,
    error: Option<String>,
    picker: Option<Picker>,
    /// The texts of "Contains any of".
    texts: Vec<Entity<InputState>>,
    preview: Option<Result<MatchPreview, String>>,
    /// The server is of the release before the preview: there is none to show.
    no_preview: bool,
    preview_task: Option<Task<()>>,
    /// What the preview was last asked, and its number: an answer to an older question is
    /// dropped.
    preview_asked: Option<serde_json::Value>,
    preview_seq: u64,
    /// "Split…", which Remove split gives the focus to.
    split_focus: FocusHandle,
    preview_focus: FocusHandle,
    preview_row: usize,
    preview_scroll: ScrollHandle,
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
        room: Room,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut inputs = HashMap::new();
        for (key, placeholder) in TEXT_FIELDS {
            let value = form.get(key);
            let input = cx.new(|cx| {
                let mut s = if key == "exact_text" {
                    bank_text_input(window, cx)
                } else {
                    InputState::new(window, cx)
                };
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
        let payee = PayeeField::new(
            &inputs["payee"],
            backend.clone().into(),
            &form.get("account"),
            window,
            cx,
        );
        let mut dates = HashMap::new();
        let today = crate::bills::dates::today();
        for (key, label) in [("dtstart", "Starts from"), ("ends_on", "Last date")] {
            let value = Some(form.get(key)).filter(|v| !v.is_empty());
            let field = cx.new(|cx| DateField::new(label, value, &today, window, cx));
            cx.subscribe(&field, move |this, _, ev: &DateFieldEvent, cx| {
                let DateFieldEvent::Changed(day) = ev;
                this.set(key, day.as_deref().unwrap_or(""), cx);
            })
            .detach();
            dates.insert(key, field);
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
            "match_days",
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
                move |this: &mut Self, v, window, cx| {
                    this.set(key, &v, cx);
                    if key == "account" {
                        this.payee.set_account(&v, window, cx);
                    }
                },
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
            room,
            focus: cx.focus_handle().tab_stop(false),
            backend,
            accounts,
            categories,
            form,
            inputs,
            payee,
            dates,
            choices,
            lines: Vec::new(),
            difference_category,
            saving: false,
            error: None,
            picker: None,
            texts: Vec::new(),
            preview: None,
            no_preview: false,
            preview_task: None,
            preview_asked: None,
            preview_seq: 0,
            split_focus: cx.focus_handle().tab_stop(true),
            preview_focus: cx.focus_handle().tab_stop(true),
            preview_row: 0,
            preview_scroll: ScrollHandle::new(),
            pending_lines: None,
            scroll: ScrollHandle::new(),
        };
        this.rebuild_lines(window, cx);
        this.rebuild_texts(window, cx);
        this.load_preview(false, cx);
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
        self.load_preview(true, cx);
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

    /// The fields of "Contains any of", one per text.
    fn rebuild_texts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.texts = (0..self.form.texts.len())
            .map(|i| {
                let value = self.form.texts[i].text.clone();
                let input = cx.new(|cx| {
                    let mut s = bank_text_input(window, cx).placeholder("ACME GYM");
                    s.set_value(value, window, cx);
                    s
                });
                cx.subscribe_in(
                    &input,
                    window,
                    move |this, input, ev: &InputEvent, _, cx| {
                        if let InputEvent::Change = ev
                            && let Some(t) = this.form.texts.get_mut(i)
                        {
                            t.text = input.read(cx).value().to_string();
                            this.load_preview(true, cx);
                            cx.notify();
                        }
                    },
                )
                .detach();
                input
            })
            .collect();
    }

    fn add_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.form.texts.len() >= form::TEXTS_MAX {
            return;
        }
        self.form.texts.push(BankText::default());
        self.rebuild_texts(window, cx);
        if let Some(t) = self.texts.last() {
            t.update(cx, |s, cx| s.focus(window, cx));
        }
        cx.notify();
    }

    fn remove_text(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        if i < self.form.texts.len() {
            self.form.texts.remove(i);
            self.rebuild_texts(window, cx);
            // The focus goes to the text now in its place, else to the choice.
            match self.texts.get(i).or(self.texts.last()) {
                Some(t) => t.update(cx, |s, cx| s.focus(window, cx)),
                None => self.choices["payee_match"].focus(window, cx),
            }
            self.load_preview(true, cx);
            cx.notify();
        }
    }

    fn set_lines(&mut self, lines: Vec<LineDraft>, window: &mut Window, cx: &mut Context<Self>) {
        self.form.lines.set_lines(lines);
        self.rebuild_lines(window, cx);
        cx.notify();
    }

    fn open_lines(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.form.open_lines();
        self.rebuild_lines(window, cx);
        // The button is gone: the first line takes the focus.
        if let Some(l) = self.lines.first() {
            l.category.focus(window, cx);
        }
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

    // ---- match preview ---------------------------------------------------------------------

    /// Ask which recent bank transactions the form as it stands matches, once typing pauses. A
    /// change the preview does not depend on (the category, a split line) asks nothing.
    fn load_preview(&mut self, debounce: bool, cx: &mut Context<Self>) {
        let body = self.form.preview_body(&self.accounts);
        if self.no_preview || body == self.preview_asked {
            return;
        }
        self.preview_asked = body.clone();
        self.preview_seq += 1;
        let seq = self.preview_seq;
        let Some(body) = body else {
            // Nothing to compare with until the rule or the day is there.
            self.preview_task = None;
            self.preview = None;
            return;
        };
        let backend = self.backend.clone();
        self.preview_task = Some(cx.spawn(async move |this, cx| {
            if debounce {
                cx.background_executor().timer(PREVIEW_DEBOUNCE).await;
            }
            this.update(cx, |this, cx| {
                let path = "/schedules/match-preview".to_string();
                send(
                    this,
                    backend,
                    "POST",
                    path,
                    Some(body),
                    cx,
                    move |this, r, cx| {
                        if this.preview_seq != seq {
                            return;
                        }
                        // The route is new with the list of bank texts; before it, the path is a
                        // schedule's, which takes no POST.
                        if let Err(e) = &r
                            && let Some(NetError::Status(405, _)) = e.net.as_deref()
                        {
                            this.no_preview = true;
                            this.form.one_text = true;
                            cx.notify();
                            return;
                        }
                        let r = match r {
                            Ok(v) => serde_json::from_value(v).map_err(|e| e.to_string()),
                            Err(e) => Err(e.words),
                        };
                        report::event(
                            cx,
                            "bills_match_preview",
                            serde_json::json!({
                                "matched": r.as_ref().ok().map(|p: &MatchPreview| p.matched),
                                "scanned": r.as_ref().ok().map(|p| p.scanned),
                                "error": r.as_ref().err(),
                            }),
                        );
                        let rows = r.as_ref().map(|p| p.rows.len()).unwrap_or(0);
                        this.preview_row = this.preview_row.min(rows.saturating_sub(1));
                        this.preview = Some(r);
                        cx.notify();
                    },
                );
            })
            .ok();
        }));
    }

    /// The preview as drawn (tests): "N of M match", then each row's words.
    pub fn preview_for_test(&self) -> Option<(String, Vec<String>)> {
        let p = self.preview.as_ref()?.as_ref().ok()?;
        Some((
            match_count(p),
            p.rows
                .iter()
                .map(|r| preview_words(r, self.currency()))
                .collect(),
        ))
    }

    fn move_preview(&mut self, by: isize, cx: &mut Context<Self>) {
        let n = match &self.preview {
            Some(Ok(p)) => p.rows.len(),
            _ => 0,
        };
        self.preview_row = moved(self.preview_row, by, n);
        self.preview_scroll.scroll_to_item(self.preview_row);
        cx.notify();
    }

    // ---- save ------------------------------------------------------------------------------

    pub fn save(&mut self, cx: &mut Context<Self>) {
        // A date typed without leaving its field counts (Ctrl+Enter from the field).
        for (key, field) in self.dates.clone() {
            if let Ok(day) = field.read(cx).current(cx) {
                self.form.set(key, day.as_deref().unwrap_or(""));
            }
        }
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
                Opt::list(&self.form.bank_text_options()),
                self.form.get("payee_match"),
            ),
            (
                "match_days",
                Opt::list(form::MATCH_DAYS),
                self.form.get("match_days"),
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

    fn choice(&self, key: &'static str, label: &str, disabled: bool) -> gpui::Div {
        let c = &self.choices[key];
        tag(
            format!("bills-form-{key}"),
            c.element(format!("bills-form-{key}"), label, disabled),
        )
        .w_full()
    }

    /// What a date field reads now (`dtstart`, `ends_on`), typed or chosen (tests).
    pub fn date_now_for_test(&self, key: &str, cx: &App) -> Option<String> {
        self.dates.get(key)?.read(cx).current(cx).ok().flatten()
    }

    fn date(&self, key: &'static str) -> impl IntoElement {
        tag(format!("bills-form-{key}"), self.dates[key].clone()).w_full()
    }

    fn text(&self, key: &'static str, label: &str) -> gpui::Div {
        text_input(format!("bills-form-{key}"), label, &self.inputs[key])
    }

    fn split_section(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let t = tokens(cx);
        if !self.form.lines_open {
            return div()
                .flex()
                .child(tag(
                    "bills-form-split",
                    ui::button("bills-form-split", "Split…")
                        .track_focus(&self.split_focus)
                        .on_press(ui::pressed(cx, |this, w, cx| this.open_lines(w, cx))),
                ))
                .into_any_element();
        }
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
            .aria_label("Split")
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .rounded_md()
            .border_1()
            .border_color(hsla(t.border))
            .child(ui::section_label("Split", cx))
            .child(help(form::SPLIT_HELP, cx))
            .when(lines.lines.iter().any(|l| l.from_loan_terms), |d| {
                d.child(help(form::LOAN_HELP, cx))
            })
            .when(!lines.lines.is_empty(), |d| {
                d.child(
                    div()
                        .flex()
                        .gap_2()
                        .text_xs()
                        .text_color(hsla(t.text_secondary))
                        .child(line_cell(LINE_CATEGORY).child("Category or account"))
                        .child(line_cell(LINE_AMOUNT).child("Amount"))
                        .child(line_cell(LINE_MEMO).child("Memo"))
                        .child(div().w(LINE_REMOVE).flex_shrink_0()),
                )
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
                        div()
                            .flex()
                            .gap_2()
                            .child(
                                line_cell(LINE_CATEGORY).child(
                                    tag(
                                        format!("bills-line-{i}-category"),
                                        w.category.element(
                                            format!("bills-line-{i}-category"),
                                            &format!("Line {n} category or account"),
                                            false,
                                        ),
                                    )
                                    .w_full(),
                                ),
                            )
                            .child(line_cell(LINE_AMOUNT).child(text_input(
                                format!("bills-line-{i}-amount"),
                                &format!("Line {n} amount"),
                                &w.amount,
                            )))
                            .child(line_cell(LINE_MEMO).child(text_input(
                                format!("bills-line-{i}-memo"),
                                &format!("Line {n} memo"),
                                &w.memo,
                            )))
                            .child(remove_button(
                                format!("bills-line-{i}-remove"),
                                format!("Remove line {n}"),
                                ui::pressed(cx, move |this: &mut Self, w, cx| {
                                    let mut next = this.form.lines.lines.clone();
                                    if i < next.len() {
                                        next.remove(i);
                                    }
                                    this.set_lines(next, w, cx);
                                }),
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
                                .label("Takes the difference")
                                .accessibility_label(format!("Line {n} takes the difference"))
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
                    ui::button("bills-line-add", "Add a line").on_press(ui::pressed(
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
                    ui::button("bills-line-pick", "Use a transaction's split…")
                        .on_press(ui::pressed(cx, |this, _, cx| this.pick_lines(cx))),
                ))
                .child(tag(
                    "bills-line-clear",
                    ui::button("bills-line-clear", "Remove split").on_press(ui::pressed(
                        cx,
                        |this, w, cx| {
                            this.form.lines_open = false;
                            this.picker = None;
                            this.set_lines(Vec::new(), w, cx);
                            w.focus(&this.split_focus, cx);
                        },
                    )),
                )),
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
                            values::money(r.amount.as_deref(), self.currency()),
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
                .when(
                    lines.on_difference == "line"
                        && !lines.lines.iter().any(|l| l.takes_difference),
                    |d| d.child(help(form::LINE_DIFFERENCE_HELP, cx)),
                )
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
                    d.child(help(form::ASK_DIFFERENCE_HELP, cx))
                });
        }
        if let Some(p) = lines.problem() {
            col = col.child(error("bills-lines-problem", p, cx));
        }
        col.into_any_element()
    }

    /// The Bank text criterion: how, then what it looks for.
    fn bank_text(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let mode = self.form.get("payee_match");
        let mut col = div().flex().flex_col().gap_2().child(
            self.choice("payee_match", "Bank text", false)
                .max_w(rems(18.)),
        );
        match mode.as_str() {
            "contains" => {
                for (i, (t, input)) in self.form.texts.iter().zip(&self.texts).enumerate() {
                    let n = i + 1;
                    let anywhere = t.anywhere;
                    col = col.child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_x_3()
                            .gap_y_1()
                            .child(div().flex_1().min_w(rems(9.)).child(text_input(
                                format!("bills-text-{i}"),
                                &format!("Bank text {n}"),
                                input,
                            )))
                            .child(
                                div()
                                    .flex()
                                    .flex_shrink_0()
                                    .items_center()
                                    .gap_1()
                                    .child(tag(
                                        format!("bills-text-{i}-anywhere"),
                                        Checkbox::new(("bills-text-anywhere", i))
                                            .label("Also inside a longer word")
                                            .accessibility_label(format!(
                                                "Bank text {n}, also inside a longer word"
                                            ))
                                            .checked(anywhere)
                                            .on_press(ui::pressed(cx, move |this, _, cx| {
                                                if let Some(t) = this.form.texts.get_mut(i) {
                                                    t.anywhere = !t.anywhere;
                                                }
                                                this.load_preview(true, cx);
                                                cx.notify();
                                            })),
                                    ))
                                    .child(remove_button(
                                        format!("bills-text-{i}-remove"),
                                        format!("Remove bank text {n}"),
                                        ui::pressed(cx, move |this: &mut Self, w, cx| {
                                            this.remove_text(i, w, cx)
                                        }),
                                    )),
                            ),
                    );
                }
                let full = self.form.texts.len() >= form::TEXTS_MAX;
                let add = if full {
                    "bills-text-add-off"
                } else {
                    "bills-text-add"
                };
                col = col.child(
                    div().flex().child(tag(
                        add,
                        ui::button(add, "Add text")
                            .disabled(full)
                            .when(full, |b| {
                                b.accessibility_label(format!("Add text. {}", form::TEXTS_FULL))
                                    .tooltip(form::TEXTS_FULL)
                            })
                            .on_press(ui::pressed(cx, |this, w, cx| this.add_text(w, cx))),
                    )),
                );
            }
            "equals" => col = col.child(self.text("exact_text", "Bank text, exactly")),
            _ => {
                let (lead, name, tail) = self.looks_for();
                col = col.child(words_with("bills-bank-text-words", &lead, &name, &tail, cx));
            }
        }
        col.into_any_element()
    }

    /// The line under the first Bank text choice: its words, with the name it looks for between.
    fn looks_for(&self) -> (String, String, String) {
        if let Some(payee) = self.form.looks_like() {
            return ("The bank's text has the words".into(), payee, ".".into());
        }
        if !self.form.is_transfer() {
            return (
                "Enter the payee above.".into(),
                String::new(),
                String::new(),
            );
        }
        let said = match &self.preview {
            Some(Ok(p)) => p.transfer_text.clone(),
            _ => None,
        };
        let target = self.form.get("target");
        let name = said
            .as_ref()
            .map(|t| t.account_name.clone())
            .or_else(|| {
                self.accounts
                    .iter()
                    .find(|a| format!("[{}]", a.path) == target)
                    .map(|a| a.name.clone())
            })
            .unwrap_or_default();
        let tail = if said.is_some_and(|t| t.transfer_words) {
            ", or a word such as payment or transfer."
        } else {
            "."
        };
        ("The bank's text has the name".into(), name, tail.into())
    }

    /// The Amount criterion: how close, and the amounts it takes as figures.
    fn amount_match(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let within = self.form.get("amount_match") == "within";
        let preview = self.preview.as_ref().and_then(|p| p.as_ref().ok());
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                self.choice("amount_match", "Amount criterion", false)
                    .max_w(rems(18.)),
            )
            .when(within, |d| {
                d.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            self.text("within_amount", "Give or take, as an amount")
                                .w(rems(6.)),
                        )
                        .child(note("or", cx))
                        .child(
                            self.text("within_percent", "Give or take, as a percent")
                                .w(rems(5.)),
                        )
                        .child(note("percent", cx)),
                )
            })
            .children(
                self.form
                    .amount_words(preview, self.currency())
                    .map(|(lead, figures)| {
                        words_with("bills-amount-words", &lead, &figures, "", cx)
                    }),
            )
            .into_any_element()
    }

    /// The currency of the form's account.
    fn currency(&self) -> &str {
        let path = self.form.get("account");
        self.accounts
            .iter()
            .find(|a| a.path == path)
            .map(|a| a.currency.as_str())
            .unwrap_or("USD")
    }

    /// "Recent bank transactions on this account": each held to the three criteria.
    fn preview_section(
        &self,
        wide: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let t = tokens(cx);
        let mut count = None;
        let body = match &self.preview {
            None if self.preview_asked.is_none() => status(
                "bills-preview-status",
                "Enter when it happens to see what matches.",
                cx,
            ),
            None => status("bills-preview-status", "Loading bank transactions…", cx),
            Some(Err(e)) => error(
                "bills-preview-error",
                format!("Could not compare them: {e}"),
                cx,
            ),
            Some(Ok(p)) => {
                count = (p.scanned > 0).then(|| match_count(p));
                self.preview_table(p, wide, window, cx)
            }
        };
        div()
            .id("bills-form-preview")
            .debug_selector(|| "bills-form-preview".into())
            .role(Role::Group)
            .aria_label(form::PREVIEW_TITLE)
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .rounded_md()
            .border_1()
            .border_color(hsla(t.border))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .justify_between()
                    .gap_x_3()
                    .child(ui::section_label(form::PREVIEW_TITLE, cx))
                    .children(count.map(|c| status("bills-preview-count", c, cx))),
            )
            .child(body)
            .into_any_element()
    }

    fn preview_table(
        &self,
        p: &MatchPreview,
        wide: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let t = tokens(cx);
        let currency = self.currency();
        let mut columns = vec![
            Column::date("date", "Date"),
            Column::fill("text", "Bank text"),
            Column::amount("amount", "Amount"),
        ];
        if wide {
            columns.push(Column::whole("verdict", "", rems(9.)));
        }
        let rows = p
            .rows
            .iter()
            .enumerate()
            .map(|(ix, r)| {
                let verdict = form::verdict(r);
                let said = if r.matches {
                    badge(verdict, t.positive, cx).into_any_element()
                } else {
                    div()
                        .w_full()
                        .min_w_0()
                        .py_1()
                        .text_xs()
                        .whitespace_normal()
                        .text_color(hsla(t.text_secondary))
                        .child(verdict)
                        .into_any_element()
                };
                let mut text = div()
                    .min_w_0()
                    .w_full()
                    .py_1()
                    .flex()
                    .flex_col()
                    .items_start()
                    // Read whole: the cell would cut it at one line.
                    .whitespace_normal()
                    .line_clamp(6)
                    .child(bank_text_of(r));
                let mut verdict_cell = None;
                if wide {
                    verdict_cell = Some(said);
                } else {
                    text = text.child(said);
                }
                let dim = !r.matches;
                let tone =
                    move |d: gpui::Div| d.when(dim, |d| d.text_color(hsla(t.text_secondary)));
                let row = Row::item(ix.to_string(), preview_words(r, currency))
                    .cell(tone(div()).child(format_date(Some(&r.date))))
                    .cell(tone(text))
                    .cell(tone(div()).child(values::money(Some(&r.amount), currency)));
                match verdict_cell {
                    Some(v) => row.cell(v),
                    None => row,
                }
            })
            .collect();
        let focused = self.preview_focus.is_focused(window);
        let table = Table::new("bills-preview", form::PREVIEW_TITLE, columns)
            .rows(rows)
            .focused(focused.then_some(self.preview_row))
            .scroll(&self.preview_scroll)
            .end_width(rems(0.))
            .empty("None in the last 180 days.");
        let table = if p.rows.is_empty() {
            table
        } else {
            table.track_focus(&self.preview_focus)
        };
        table
            .render(window, cx)
            .text_sm()
            .max_h(rems(20.))
            .rounded_sm()
            .border_1()
            .border_color(ui::focus_border(focused, cx))
            .on_action(cx.listener(|this, _: &SelectNext, _, cx| this.move_preview(1, cx)))
            .on_action(cx.listener(|this, _: &SelectPrev, _, cx| this.move_preview(-1, cx)))
            .on_action(cx.listener(|this, _: &SelectPageDown, _, cx| this.move_preview(8, cx)))
            .on_action(cx.listener(|this, _: &SelectPageUp, _, cx| this.move_preview(-8, cx)))
            .on_action(cx.listener(|this, _: &SelectFirst, _, cx| {
                this.move_preview(-(this.preview_row as isize), cx)
            }))
            .on_action(cx.listener(|this, _: &SelectLast, _, cx| this.move_preview(1000, cx)))
            .into_any_element()
    }
}

/// "4 of 18 match": every bank transaction compared, listed or not.
fn match_count(p: &MatchPreview) -> String {
    format!("{} of {} match", p.matched, p.scanned)
}

/// What the bank wrote: its description, with its payee when that says something else.
fn bank_text_of(r: &api::MatchPreviewRow) -> String {
    let said = |v: &Option<String>| v.clone().filter(|s| !s.trim().is_empty());
    match (said(&r.payee), said(&r.description)) {
        (Some(p), Some(d)) if !d.to_lowercase().contains(&p.to_lowercase()) => format!("{p} · {d}"),
        (_, Some(d)) => d,
        (Some(p), None) => p,
        (None, None) => "no bank text".into(),
    }
}

/// A preview row in words.
fn preview_words(r: &api::MatchPreviewRow, currency: &str) -> String {
    format!(
        "{}, {}, {}, {}",
        format_date(Some(&r.date)),
        bank_text_of(r),
        values::money_spoken(Some(&r.amount), currency),
        form::verdict(r)
    )
}

/// A field for a bank text: it holds no more than the server takes.
fn bank_text_input(window: &mut Window, cx: &mut Context<InputState>) -> InputState {
    InputState::new(window, cx).validate(|text, _| text.chars().count() <= BankText::MAX)
}

/// Words under a field or a heading.
fn help(text: &str, cx: &App) -> gpui::Div {
    div()
        .text_xs()
        .text_color(hsla(tokens(cx).text_secondary))
        .child(text.to_string())
}

/// A line of muted words with the name or the figures it is about in the main colour, heard as
/// one sentence.
fn words_with(
    id: &'static str,
    lead: &str,
    strong: &str,
    tail: &str,
    cx: &App,
) -> gpui::AnyElement {
    let t = tokens(cx);
    let text = if strong.is_empty() {
        format!("{lead}{tail}")
    } else {
        format!("{lead} {strong}{tail}")
    };
    let from = lead.len() + 1;
    let styled = gpui::StyledText::new(text.clone()).with_highlights(
        (!strong.is_empty())
            .then(|| {
                (
                    from..from + strong.len(),
                    gpui::HighlightStyle {
                        color: Some(hsla(t.text)),
                        font_weight: Some(gpui::FontWeight::MEDIUM),
                        ..Default::default()
                    },
                )
            })
            .into_iter()
            .collect::<Vec<_>>(),
    );
    div()
        .id(id)
        .debug_selector(move || id.to_string())
        .role(Role::Status)
        .aria_label(text)
        .text_sm()
        .text_color(hsla(t.text_secondary))
        .child(styled)
        .into_any_element()
}

/// One of the form's groups: its heading, its sub-line and its fields, a line above it unless it
/// is the first.
fn group(
    id: &'static str,
    title: &'static str,
    sub: gpui::AnyElement,
    first: bool,
    cx: &App,
) -> gpui::Stateful<gpui::Div> {
    let t = tokens(cx);
    div()
        .id(id)
        .debug_selector(move || id.to_string())
        .role(Role::Group)
        .aria_label(title)
        .flex()
        .flex_col()
        .gap_3()
        .when(!first, |d| {
            d.mt_2().pt_4().border_t_1().border_color(hsla(t.border))
        })
        .child(
            div()
                .flex()
                .flex_col()
                .child(
                    ui::heading(format!("{id}-title"), 3, title)
                        .font_weight(gpui::FontWeight::SEMIBOLD),
                )
                .child(sub),
        )
}

/// Fields side by side where they fit, one under the other where they do not.
fn side_by_side() -> gpui::Div {
    div().flex().flex_wrap().items_start().gap_3()
}

/// A field in [`side_by_side`].
fn half(f: gpui::Div) -> gpui::Div {
    f.flex_grow(1.).flex_basis(rems(13.)).min_w_0()
}

/// One criterion on one line: its name, then its controls.
fn criterion(name: &'static str, control: impl IntoElement, first: bool, cx: &App) -> gpui::Div {
    let t = tokens(cx);
    div()
        .flex()
        .gap_3()
        .when(!first, |d| {
            d.pt_3().border_t_1().border_color(hsla(t.border))
        })
        .child(
            div()
                .w(rems(5.5))
                .flex_shrink_0()
                .pt_1()
                .text_sm()
                .font_weight(gpui::FontWeight::MEDIUM)
                .child(name),
        )
        .child(div().flex_1().min_w_0().child(control))
}

/// The split's columns, as shares of the row.
const LINE_CATEGORY: f32 = 4.;
const LINE_AMOUNT: f32 = 2.2;
const LINE_MEMO: f32 = 2.6;
const LINE_REMOVE: gpui::Rems = gpui::Rems(2.);

fn line_cell(share: f32) -> gpui::Div {
    div()
        .flex_grow(share)
        .flex_shrink(1.)
        .flex_basis(px(0.))
        .min_w_0()
}

/// The quiet × that takes a line or a text out.
fn remove_button(
    id: String,
    name: String,
    press: impl Fn(&mut Window, &mut App) + 'static,
) -> gpui::Div {
    tag(
        id.clone(),
        controls::button(id, "×", controls::Kind::Quiet)
            .accessibility_label(name.clone())
            .tooltip(name)
            .on_press(press),
    )
    .w(LINE_REMOVE)
    .flex()
    .items_center()
    .justify_center()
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
        // "Contains any of" chosen for the first time starts a text.
        if self.texts.len() != self.form.texts.len() {
            self.rebuild_texts(window, cx);
        }
        self.sync_choices(window, cx);
        // A date the form set itself (choosing "once" starts on the next due day) shows.
        for (key, field) in self.dates.clone() {
            let want = Some(self.form.get(key)).filter(|v| !v.is_empty());
            let f = field.read(cx);
            if f.value() != want.as_deref() && !f.focus_handle(cx).contains_focused(window, cx) {
                field.update(cx, |f, cx| f.set_quietly(want, window, cx));
            }
        }
        let f = &self.form;
        let title = f.title();
        let cadence = f.cadence();
        let once = f.once();
        let transfer = f.is_transfer();
        let card = f.card(&self.accounts).cloned();
        let estimated = f.get("amount_type") == "estimated";
        let ends_on = f.get("ends") == "on";
        let payment = f.get("payment_amount");
        let later = f.get("later_estimate");
        let existing = f.existing.is_some();
        let auto_enter = f.get("auto_enter") == "true";
        let can_save = f.can_save() && !self.saving;
        let problems = f.problems();
        let summary = f.summary();

        let sheet_width = width_in(self.room.get());
        let mut what = group(
            "bills-group-what",
            form::WHAT_IT_IS.0,
            note(
                if f.card(&self.accounts).is_some() {
                    form::CARD_PAYMENT
                } else {
                    form::WHAT_IT_IS.1
                },
                cx,
            )
            .into_any_element(),
            true,
            cx,
        )
        .child(
            side_by_side()
                .child(half(field(
                    "Account",
                    self.choice("account", "Account", existing),
                    None,
                    cx,
                )))
                .child(half(field(
                    "Category, or transfer to",
                    self.choice("target", "Category, or transfer to", false),
                    None,
                    cx,
                ))),
        )
        .child(
            side_by_side()
                .when(!transfer, |d| {
                    let payee = self.payee.element("bills-form-payee", "Payee", cx);
                    d.child(half(field("Payee", payee, Some(form::PAYEE_HELP), cx)))
                })
                .child(half(field("Memo", self.text("memo", "Memo"), None, cx))),
        );
        if let Some(card) = &card {
            let help = match card.statement_close_day {
                Some(day) => format!("Sized from the statement that closes on day {day}."),
                None => "Set the card's statement closing day for this to take effect.".into(),
            };
            what = what.child(
                side_by_side()
                    .child(half(field(
                        "Card payment",
                        self.choice("payment_amount", "Card payment", false),
                        Some(&help),
                        cx,
                    )))
                    .when(!payment.is_empty(), |d| {
                        d.child(half(field(
                            "Later payments",
                            self.choice("later_estimate", "Later payments", false),
                            None,
                            cx,
                        )))
                        .when(later != "fixed", |d| {
                            d.child(half(field(
                                "Statements to average",
                                self.text("later_window", "Statements to average"),
                                None,
                                cx,
                            )))
                        })
                    }),
            );
        }
        let amount_label = if estimated {
            "Fallback amount"
        } else {
            "Amount (negative = money out)"
        };
        what = what
            .child(
                side_by_side()
                    .child(half(field(
                        "Amount",
                        self.choice("amount_type", "Amount", false),
                        None,
                        cx,
                    )))
                    .when(estimated, |d| {
                        d.child(half(field(
                            "Estimate basis",
                            self.choice("estimate_basis", "Estimate basis", false),
                            None,
                            cx,
                        )))
                    })
                    .child(half(field(
                        amount_label,
                        self.text("amount", amount_label),
                        None,
                        cx,
                    ))),
            )
            .when(!transfer, |d| d.child(self.split_section(cx)));

        let mut repeats = side_by_side().child(half(field(
            "Repeats",
            self.choice("cadence", "Repeats", false),
            None,
            cx,
        )));
        match cadence {
            Cadence::Once => {}
            Cadence::Weekly | Cadence::Biweekly => {
                repeats = repeats.child(half(field(
                    "Weekday",
                    self.choice("weekday", "Weekday", false),
                    None,
                    cx,
                )))
            }
            Cadence::Custom => {
                repeats = repeats.child(half(field(
                    "Rule (RFC 5545 RRULE)",
                    self.text("custom", "Rule (RFC 5545 RRULE)"),
                    None,
                    cx,
                )))
            }
            Cadence::Monthly | Cadence::Quarterly | Cadence::Yearly | Cadence::Semimonthly => {
                let label = if cadence == Cadence::Semimonthly {
                    "First day of month"
                } else {
                    "Day of month (1–28)"
                };
                repeats = repeats
                    .child(half(field(label, self.text("day", label), None, cx)))
                    .when(cadence == Cadence::Semimonthly, |d| {
                        d.child(half(field(
                            "Second day of month",
                            self.text("day2", "Second day of month"),
                            None,
                            cx,
                        )))
                    })
                    .when(cadence == Cadence::Yearly, |d| {
                        d.child(half(field(
                            "Month (1–12)",
                            self.text("month", "Month (1–12)"),
                            None,
                            cx,
                        )))
                    });
            }
        }
        let when = group(
            "bills-group-when",
            form::WHEN,
            status("bills-form-summary", summary, cx),
            false,
            cx,
        )
        .child(repeats)
        .child(
            side_by_side()
                .child(half(field(
                    if once { "On" } else { "Starts from" },
                    self.date("dtstart"),
                    (cadence == Cadence::Biweekly).then_some(form::START_HELP),
                    cx,
                )))
                .when(!once, |d| {
                    d.child(half(field(
                        "Ends",
                        self.choice("ends", "Ends", false),
                        None,
                        cx,
                    )))
                    .when(ends_on, |d| {
                        d.child(half(field(
                            "Last date",
                            self.date("ends_on"),
                            Some(form::ENDS_HELP),
                            cx,
                        )))
                    })
                })
                .child(half(field(
                    "Date certainty",
                    self.choice("date_type", "Date certainty", false),
                    None,
                    cx,
                ))),
        )
        .child(
            Checkbox::new("bills-form-auto-enter")
                .label("Enter automatically on the due date")
                .accessibility_label("Enter automatically on the due date")
                .checked(auto_enter)
                .on_press(ui::pressed(cx, |this, _, cx| {
                    let on = this.form.get("auto_enter") != "true";
                    this.set("auto_enter", if on { "true" } else { "false" }, cx)
                })),
        );

        let bank_text = self.bank_text(cx);
        let amount_match = self.amount_match(cx);
        let preview = (!self.no_preview)
            .then(|| self.preview_section(sheet_width >= px(VERDICT_COLUMN), window, cx));
        let matching = group(
            "bills-group-matching",
            form::HOW_MATCHED.0,
            note(form::HOW_MATCHED.1, cx).into_any_element(),
            false,
            cx,
        )
        .child(criterion("Bank text", bank_text, true, cx))
        .child(criterion("Amount", amount_match, false, cx))
        .child(criterion(
            "Date",
            div()
                .flex()
                .items_center()
                .gap_2()
                .text_sm()
                .child("Within")
                .child(
                    self.choice("match_days", "Days either side of the due date", false)
                        .w(rems(4.5)),
                )
                .child("days of the due date"),
            false,
            cx,
        ))
        .children(preview);
        let body = div()
            .flex()
            .flex_col()
            .gap_3()
            .child(what)
            .child(when)
            .child(matching);
        // The shared sheet (issue #81): title, scrolling body, fixed footer, the desktop's
        // button order, Ctrl+Enter and Esc.
        let mut sheet = Sheet::new("bills-sheet", title)
            .buttons("bills-form")
            .focus(&self.focus)
            .scroll(&self.scroll)
            .next_on_enter(
                self.inputs
                    .values()
                    .map(|i| i.focus_handle(cx))
                    .chain(self.texts.iter().map(|i| i.focus_handle(cx)))
                    .chain(self.dates.values().map(|d| d.focus_handle(cx)))
                    .collect::<Vec<_>>(),
            )
            .child(body)
            .width(sheet_width);
        // One hint, for the first thing that is missing.
        if let Some(p) = problems.into_iter().next() {
            sheet = sheet.note(status("bills-form-hint", p, cx));
        }
        sheet
            .error(self.error.clone())
            .save(if existing { "Save" } else { "Create" }, can_save, false)
            .on_save(ui::pressed(cx, |this, _, cx| this.save(cx)))
            .on_cancel(ui::pressed(cx, |this, _, cx| this.cancel(cx)))
            .beside()
            .render(cx)
    }
}
