//! A schedule's occurrences panel, under its row (the web page's instances panel): each live
//! occurrence with its due date, slot, amount and badges, and its ⋯ menu ([`super::menu`]):
//! Enter, Override… (amount and date), Statement… (a card payment's statement balance), Reset
//! (undo an override), Update evidence… and Skip; its certainty badge is a disclosure of what
//! the estimate is based on (information stays on the row, as on the web); and the recently
//! matched occurrences. Override, Statement and Update evidence open their form under the occurrence
//! with the focus in it; Save, Cancel or Esc close it and the focus goes back to the row (L59).

use super::widgets::{Choice, Opt, badge, error, field, note, status, tag, text_input, was};
use super::{BillsPage, Item, send};
use crate::appearance::{hsla, tokens};
use crate::bills::Backend;
use crate::bills::api::{ActionOut, Instance, ScheduleDetail};
use crate::bills::dates::format_date;
use crate::bills::glow::{FieldGlows, Fields};
use crate::bills::rows::{
    self, basis_badge, certainty_details, certainty_label, money, occurrence_status,
};
use crate::commands::Dismiss;
use crate::live;
use crate::report;
use crate::shell::agent_panel;
use crate::ui;
use crate::ui::PressExt as _;
use gpui::{
    AccessibleAction, AnyElement, App, AppContext as _, Context, Entity, IntoElement, Role,
    SharedString, Window, canvas, div, prelude::*, px,
};
use gpui_component::Disableable as _;
use gpui_component::Sizable as _;
use gpui_component::button::ButtonVariants as _;
use gpui_component::input::InputState;
use std::collections::{HashMap, HashSet};
use std::time::Instant;

pub(super) struct Override {
    tx: String,
    amount: Entity<InputState>,
    date: Entity<InputState>,
}

pub(super) struct Statement {
    tx: String,
    balance: Entity<InputState>,
    closed: Entity<InputState>,
    minimum: Entity<InputState>,
}

pub(super) struct Evidence {
    tx: String,
    dimension: String,
    state: String,
    source: String,
    dimension_choice: Choice,
    state_choice: Choice,
    source_choice: Choice,
    as_of: Entity<InputState>,
    note: Entity<InputState>,
    value: Entity<InputState>,
    saved: bool,
    error: Option<String>,
}

/// The forms an occurrence's menu opens under it.
#[derive(Clone, Copy)]
enum Form {
    Override,
    Statement,
    Evidence,
}

pub(super) struct Panel {
    /// The row it is open under (`account:schedule`).
    pub key: String,
    pub schedule_id: String,
    card_payment: bool,
    detail: Option<ScheduleDetail>,
    error: Option<String>,
    pub live: Option<live::Subscription>,
    pub glows: FieldGlows,
    shown: HashMap<String, Fields>,
    editing: Option<Override>,
    stating: Option<Statement>,
    evidence: Option<Evidence>,
    /// Entered, but the server is waiting for review of the proposed match.
    waiting: Option<String>,
    matched_open: bool,
    details: HashSet<String>,
}

impl Panel {
    /// A payment to a credit card: its occurrences offer Statement.
    pub fn card_payment(&self) -> bool {
        self.card_payment
    }

    pub fn instances(&self) -> &[Instance] {
        self.detail
            .as_ref()
            .map(|d| &d.instances[..])
            .unwrap_or(&[])
    }
}

fn occurrence_fields(i: &Instance) -> Fields {
    vec![
        ("date", format_date(Some(&i.date))),
        ("amount", money(i.amount.as_deref())),
        ("slot", format_date(i.occurrence_date.as_deref())),
        ("status", occurrence_status(i).unwrap_or("").to_string()),
    ]
}

fn input(value: &str, placeholder: &str, window: &mut Window, cx: &mut App) -> Entity<InputState> {
    let (value, placeholder) = (value.to_string(), placeholder.to_string());
    cx.new(|cx| {
        let mut s = InputState::new(window, cx);
        if !placeholder.is_empty() {
            s = s.placeholder(placeholder);
        }
        s.set_value(value, window, cx);
        s
    })
}

impl BillsPage {
    pub(super) fn toggle_occurrences(
        &mut self,
        key: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let _ = window;
        if self.panel.as_ref().is_some_and(|p| p.key == key) {
            self.panel = None;
            report::event(cx, "bills_occurrences", serde_json::json!({"open": false}));
            // The focus goes back to the row (it may have been on an occurrence).
            if let Some(ix) = self
                .items
                .iter()
                .position(|i| matches!(i, Item::Schedule { key: k } if k == key))
            {
                self.selected = ix;
            }
            self.rebuild_items();
            cx.notify();
            return;
        }
        let Some((g, r)) = self.row(key) else { return };
        let s = r.schedule.clone();
        let card_payment = rows::card_payment(&s, &self.accounts);
        let _ = g;
        let server = matches!(self.backend, Some(Backend::Server(_)));
        self.panel = Some(Panel {
            key: key.to_string(),
            schedule_id: s.id.clone(),
            card_payment,
            detail: None,
            error: None,
            live: server.then(|| {
                live::subscribe(
                    cx,
                    "bills-detail",
                    &format!("/schedules/{}", s.id),
                    live::protocol::query(&[]),
                )
            }),
            glows: FieldGlows::default(),
            shown: HashMap::new(),
            editing: None,
            stating: None,
            evidence: None,
            waiting: None,
            matched_open: false,
            details: HashSet::new(),
        });
        self.select_key(
            &Item::Schedule {
                key: key.to_string(),
            },
            cx,
        );
        self.reload_panel(cx);
        cx.notify();
    }

    pub(super) fn reload_panel(&mut self, cx: &mut Context<Self>) {
        let (Some(p), Some(b)) = (&self.panel, self.backend.clone()) else {
            return;
        };
        let id = p.schedule_id.clone();
        send(
            self,
            b,
            "GET",
            format!("/schedules/{id}"),
            None,
            cx,
            move |this, r, cx| {
                if this.panel.as_ref().is_none_or(|p| p.schedule_id != id) {
                    return;
                }
                match r {
                    Ok(v) => this.detail_answer(&v, false, cx),
                    Err(e) => {
                        if let Some(p) = &mut this.panel {
                            p.error = Some(e.words.clone());
                        }
                        this.failed(e, cx);
                    }
                }
            },
        );
    }

    pub(super) fn detail_answer(
        &mut self,
        v: &serde_json::Value,
        glow: bool,
        cx: &mut Context<Self>,
    ) {
        let Ok(d) = serde_json::from_value::<ScheduleDetail>(v.clone()) else {
            return;
        };
        let Some(p) = &mut self.panel else { return };
        if d.schedule.id != p.schedule_id {
            return;
        }
        let first = p.detail.is_none();
        let fields: HashMap<String, Fields> = d
            .instances
            .iter()
            .map(|i| (i.transaction_id.clone(), occurrence_fields(i)))
            .collect();
        if glow && !first {
            let lit = p.glows.update(&p.shown, &fields, Instant::now());
            report::event(
                cx,
                "bills_live",
                serde_json::json!({"kind": "occurrences", "glowing": lit}),
            );
        }
        p.shown = fields;
        report::event(
            cx,
            "bills_detail",
            serde_json::json!({"schedule": p.schedule_id,
                "instances": d.instances.iter().map(|i| &i.transaction_id).collect::<Vec<_>>()}),
        );
        let n = d.instances.len();
        let matched = d.matched_instances.len();
        p.detail = Some(d);
        p.error = None;
        if first {
            report::event(
                cx,
                "bills_occurrences",
                serde_json::json!({"open": true, "schedule": p.schedule_id, "instances": n, "matched": matched}),
            );
        }
        if glow {
            self.glow_started(cx);
        }
        self.rebuild_items();
        cx.notify();
    }

    fn occ_done(
        &mut self,
        verb: &'static str,
        tx: String,
        r: Result<serde_json::Value, crate::bills::Failure>,
        cx: &mut Context<Self>,
    ) {
        report::event(
            cx,
            "bills_occurrence_action",
            serde_json::json!({"verb": verb, "transaction": tx, "ok": r.is_ok(),
                "error": r.as_ref().err().map(|e| e.words.clone())}),
        );
        match r {
            Ok(v) => {
                if let Some(p) = &mut self.panel {
                    if verb == "enter" {
                        let a: ActionOut = serde_json::from_value(v).unwrap_or_default();
                        p.waiting = (a.status == "expected").then(|| tx.clone());
                    }
                    p.error = None;
                }
                self.reload(cx);
            }
            Err(e) => {
                if let Some(p) = &mut self.panel {
                    p.error = Some(e.words.clone());
                }
                self.failed(e, cx);
            }
        }
        cx.notify();
    }

    /// Enter, Skip or Reset an occurrence.
    pub(super) fn occ_action(&mut self, tx: String, verb: &'static str, cx: &mut Context<Self>) {
        let Some(b) = self.backend.clone() else {
            return;
        };
        let path = match verb {
            "enter" => format!("/expected/{tx}/enter"),
            "skip" => format!("/expected/{tx}/skip"),
            _ => format!("/transactions/{tx}/reset-instance"),
        };
        send(self, b, "POST", path, None, cx, move |this, r, cx| {
            this.occ_done(verb, tx, r, cx)
        });
    }

    fn instance(&self, tx: &str) -> Option<Instance> {
        self.panel
            .as_ref()?
            .instances()
            .iter()
            .find(|i| i.transaction_id == tx)
            .cloned()
    }

    pub(super) fn start_override(
        &mut self,
        tx: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(i) = self.instance(&tx) else { return };
        let amount = input(i.amount.as_deref().unwrap_or(""), "amount", window, cx);
        let date = input(&i.date, "YYYY-MM-DD", window, cx);
        if let Some(p) = &mut self.panel {
            p.stating = None;
            p.editing = Some(Override {
                tx,
                amount: amount.clone(),
                date,
            });
        }
        amount.update(cx, |s, cx| s.focus(window, cx));
        cx.notify();
    }

    /// Only the fields the person changed: amounts compared as typed, never parsed.
    fn save_override(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(o) = self.panel.as_mut().and_then(|p| p.editing.take()) else {
            return;
        };
        self.form_closed(&o.tx, window, cx);
        let Some(i) = self.instance(&o.tx) else {
            return;
        };
        let amount = o.amount.read(cx).value().trim().to_string();
        let date = o.date.read(cx).value().trim().to_string();
        let mut body = serde_json::Map::new();
        if !amount.is_empty() && amount != i.amount.clone().unwrap_or_default() {
            body.insert("amount".into(), amount.into());
        }
        if !date.is_empty() && date != i.date {
            body.insert("date".into(), date.into());
        }
        if body.is_empty() {
            cx.notify();
            return; // nothing changed: no edit, no pin
        }
        let Some(b) = self.backend.clone() else {
            return;
        };
        let tx = o.tx.clone();
        send(
            self,
            b,
            "PATCH",
            format!("/transactions/{tx}"),
            Some(serde_json::Value::Object(body)),
            cx,
            move |this, r, cx| this.occ_done("override", tx, r, cx),
        );
    }

    pub(super) fn start_statement(
        &mut self,
        tx: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(i) = self.instance(&tx) else { return };
        let balance = input(
            i.statement_balance.as_deref().unwrap_or(""),
            "statement balance",
            window,
            cx,
        );
        let closed = input(
            i.statement_date.as_deref().unwrap_or(""),
            "YYYY-MM-DD",
            window,
            cx,
        );
        let minimum = input(
            i.minimum_due.as_deref().unwrap_or(""),
            "minimum due",
            window,
            cx,
        );
        if let Some(p) = &mut self.panel {
            p.editing = None;
            p.stating = Some(Statement {
                tx,
                balance: balance.clone(),
                closed,
                minimum,
            });
        }
        balance.update(cx, |s, cx| s.focus(window, cx));
        cx.notify();
    }

    fn save_statement(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(s) = self.panel.as_mut().and_then(|p| p.stating.take()) else {
            return;
        };
        self.form_closed(&s.tx, window, cx);
        let Some(b) = self.backend.clone() else {
            return;
        };
        let mut body = serde_json::Map::new();
        body.insert("transaction_id".into(), s.tx.clone().into());
        body.insert(
            "statement_balance".into(),
            s.balance.read(cx).value().trim().to_string().into(),
        );
        let closed = s.closed.read(cx).value().trim().to_string();
        if !closed.is_empty() {
            body.insert("statement_date".into(), closed.into());
        }
        let minimum = s.minimum.read(cx).value().trim().to_string();
        if !minimum.is_empty() {
            body.insert("minimum_due".into(), minimum.into());
        }
        let tx = s.tx.clone();
        send(
            self,
            b,
            "POST",
            "/schedules/statement-balance".into(),
            Some(serde_json::Value::Object(body)),
            cx,
            move |this, r, cx| this.occ_done("statement", tx, r, cx),
        );
    }

    /// The occurrence's Update evidence form is open.
    pub(super) fn evidence_open(&self, tx: &str) -> bool {
        self.panel
            .as_ref()
            .and_then(|p| p.evidence.as_ref())
            .is_some_and(|e| e.tx == tx)
    }

    pub(super) fn toggle_details(&mut self, tx: String, cx: &mut Context<Self>) {
        if let Some(p) = &mut self.panel
            && !p.details.remove(&tx)
        {
            p.details.insert(tx);
        }
        cx.notify();
    }

    /// An occurrence's form (Override, Statement, Update evidence) closed: the focus goes back
    /// to the occurrence's row, as the menu that opened it does.
    fn form_closed(&mut self, tx: &str, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        self.select_key(&Item::Occurrence { tx: tx.to_string() }, cx);
        cx.notify();
    }

    /// Cancel or Esc in a form: it closes without saving.
    fn cancel_form(&mut self, form: Form, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = &mut self.panel else { return };
        let tx = match form {
            Form::Override => p.editing.take().map(|o| o.tx),
            Form::Statement => p.stating.take().map(|s| s.tx),
            Form::Evidence => p.evidence.take().map(|e| e.tx),
        };
        if let Some(tx) = tx {
            self.form_closed(&tx, window, cx);
        }
    }

    /// Update evidence opens its form with the focus on its first choice; again, it closes it.
    pub(super) fn toggle_evidence(
        &mut self,
        tx: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.evidence_open(&tx) {
            if let Some(p) = &mut self.panel {
                p.evidence = None;
            }
            self.form_closed(&tx, window, cx);
            return;
        }
        let dimension_choice = Choice::new(
            Opt::list(&[("amount", "Amount"), ("date", "Date")]),
            "amount",
            false,
            window,
            cx,
            |this: &mut Self, v, w, cx| {
                if let Some(e) = this.panel.as_mut().and_then(|p| p.evidence.as_mut()) {
                    e.dimension = v;
                    e.value.update(cx, |s, cx| s.set_value("", w, cx));
                }
                cx.notify();
            },
        );
        let state_choice = Choice::new(
            Opt::list(&[
                ("estimated", "Estimated"),
                ("confirmed", "Confirmed by evidence"),
            ]),
            "estimated",
            false,
            window,
            cx,
            |this: &mut Self, v, _, cx| {
                if let Some(e) = this.panel.as_mut().and_then(|p| p.evidence.as_mut()) {
                    e.state = v;
                }
                cx.notify();
            },
        );
        let source_choice = Choice::new(
            super::widgets::evidence_sources(),
            "user",
            false,
            window,
            cx,
            |this: &mut Self, v, _, cx| {
                if let Some(e) = this.panel.as_mut().and_then(|p| p.evidence.as_mut()) {
                    e.source = v;
                }
                cx.notify();
            },
        );
        let ev = Evidence {
            tx,
            dimension: "amount".into(),
            state: "estimated".into(),
            source: "user".into(),
            dimension_choice,
            state_choice,
            source_choice,
            as_of: input("", "YYYY-MM-DD", window, cx),
            note: input("", "", window, cx),
            value: input("", "", window, cx),
            saved: false,
            error: None,
        };
        for e in [&ev.as_of, &ev.note] {
            cx.observe(e, |_, _, cx| cx.notify()).detach();
        }
        ev.dimension_choice.focus(window, cx);
        if let Some(p) = &mut self.panel {
            p.evidence = Some(ev);
        }
        cx.notify();
    }

    fn save_evidence(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(e) = self.panel.as_ref().and_then(|p| p.evidence.as_ref()) else {
            return;
        };
        let as_of = e.as_of.read(cx).value().trim().to_string();
        let note = e.note.read(cx).value().trim().to_string();
        if as_of.is_empty() || note.is_empty() {
            return;
        }
        let value = e.value.read(cx).value().trim().to_string();
        let mut evidence =
            serde_json::json!({"state": e.state, "source": e.source, "as_of": as_of, "note": note});
        if !value.is_empty() {
            evidence["value"] = value.into();
        }
        let body = serde_json::json!({ e.dimension.clone(): evidence });
        let tx = e.tx.clone();
        let Some(b) = self.backend.clone() else {
            return;
        };
        let (handle, focus) = (window.window_handle(), self.focus.clone());
        send(
            self,
            b,
            "PATCH",
            format!("/schedules/instances/{tx}/certainty"),
            Some(body),
            cx,
            move |this, r, cx| {
                if r.is_ok() {
                    // Saved: the form closes and the focus goes back to the occurrence, as the
                    // web closes it (B5). A failure keeps it open with the server's words.
                    if let Some(p) = this.panel.as_mut() {
                        p.evidence = None;
                    }
                    this.select_key(&Item::Occurrence { tx: tx.clone() }, cx);
                    cx.defer(move |cx| {
                        handle.update(cx, |_, w, cx| w.focus(&focus, cx)).ok();
                    });
                } else if let Some(e) = this.panel.as_mut().and_then(|p| p.evidence.as_mut()) {
                    e.saved = false;
                    e.error = r.as_ref().err().map(|f| f.words.clone());
                }
                report::event(
                    cx,
                    "bills_occurrence_action",
                    serde_json::json!({"verb": "evidence", "transaction": tx, "ok": r.is_ok()}),
                );
                if r.is_ok() {
                    this.reload_panel(cx);
                }
                cx.notify();
            },
        );
    }

    // ---- drawing -------------------------------------------------------------------------------

    pub(super) fn render_panel(
        &self,
        p: &Panel,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = tokens(cx);
        let (date_w, amount_w) = occurrence_widths(window, cx);
        let mut col = div()
            .id(SharedString::from(format!("bills-panel-{}", p.key)))
            .role(Role::Group)
            .aria_label(format!("Occurrences of {}", self.who(&p.key)))
            .ml_4()
            .mt_1()
            .p_2()
            .flex()
            .flex_col()
            .gap_1()
            .rounded_md()
            .border_1()
            .border_color(hsla(t.border));
        let Some(d) = &p.detail else {
            col = col.child(match &p.error {
                Some(e) => error("bills-panel-error", e.clone(), cx),
                None => status("bills-panel-loading", "Loading the occurrences…", cx),
            });
            return col.into_any_element();
        };
        if d.instances.is_empty() && d.matched_instances.is_empty() {
            col = col.child(note("No live instances.", cx));
        } else {
            col = col.child(
                div()
                    .flex()
                    .gap_2()
                    .px_2()
                    .text_xs()
                    .text_color(hsla(t.text_secondary))
                    .child(div().w(date_w).flex_shrink_0().child("Due"))
                    .child(div().w(date_w).flex_shrink_0().child("Slot"))
                    .child(
                        div()
                            .w(amount_w)
                            .flex_shrink_0()
                            .flex()
                            .justify_end()
                            .child("Amount"),
                    ),
            );
        }
        let base = self
            .items
            .iter()
            .position(|i| matches!(i, Item::Schedule { key } if *key == p.key))
            .unwrap_or(0);
        for (k, i) in d.instances.iter().enumerate() {
            col = col.child(self.render_occurrence(p, base + 1 + k, i, window, cx));
        }
        if !d.matched_instances.is_empty() {
            let open = p.matched_open;
            col = col.child(tag(
                "bills-matched",
                ui::button(
                    "bills-matched",
                    format!(
                        "{} Recently matched occurrences ({}, up to 50)",
                        if open { "▾" } else { "▸" },
                        d.matched_instances.len()
                    ),
                )
                .on_press(ui::pressed(cx, |this, _, cx| {
                    if let Some(p) = &mut this.panel {
                        p.matched_open = !p.matched_open;
                    }
                    cx.notify();
                })),
            ));
            if open {
                // Each matched occurrence: its date and amount, and its certainty as the same
                // disclosure the upcoming ones have (the original estimate beside the actual).
                for m in &d.matched_instances {
                    let tx = m.transaction_id.clone();
                    let shown = p.details.contains(&tx);
                    let mut line = div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_2()
                        .text_sm()
                        .child(format!(
                            "{} · {}",
                            format_date(Some(&m.date)),
                            money(m.amount.as_deref())
                        ));
                    if let Some(c) = &m.certainty {
                        let label = certainty_label(c);
                        let t9 = tx.clone();
                        line = line.child(tag(
                            format!("bills-matched-details-{tx}"),
                            ui::button(
                                format!("bills-matched-details-{tx}"),
                                format!("{} {label}", if shown { "▾" } else { "▸" }),
                            )
                            .xsmall()
                            .outline()
                            .accessibility_label(format!(
                                "{label}, {}",
                                if shown { "expanded" } else { "collapsed" }
                            ))
                            .on_press(ui::pressed(cx, move |this, _, cx| {
                                this.toggle_details(t9.clone(), cx)
                            })),
                        ));
                    }
                    let mut block = div().flex().flex_col().gap_1().child(line);
                    if shown && let Some(c) = &m.certainty {
                        block = block.children(
                            certainty_details(c)
                                .into_iter()
                                .map(|l| note(l, cx).text_xs()),
                        );
                    }
                    col = col.child(block);
                }
            }
        }
        if let Some(e) = &p.error {
            col = col.child(error("bills-panel-error", e.clone(), cx));
        }
        col.into_any_element()
    }

    fn render_occurrence(
        &self,
        p: &Panel,
        ix: usize,
        i: &Instance,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = tokens(cx);
        let (date_w, amount_w) = occurrence_widths(window, cx);
        let tx = i.transaction_id.clone();
        let selected = ix == self.selected;
        let focused = selected && self.focus.contains_focused(window, cx);
        let now = Instant::now();
        let reduced = crate::appearance::Appearance::global(cx).reduced_motion;
        let glow = p.glows.get(&tx, now);
        let agent = agent_panel::agent_name(cx);
        let prev = |f: &str| glow.and_then(|(g, _)| g.previous(f).map(String::from));
        let mut spoken = rows::occurrence_spoken(i);
        if let Some((g, _)) = glow {
            spoken.push_str(&format!(", {}", g.spoken(&agent)));
        }
        let tint =
            glow.map(|(_, k)| hsla(t.accent).opacity(if reduced { 0.22 } else { 0.10 + 0.30 * k }));
        let expected = i.status == "expected";
        // An expected occurrence's actions are in its ⋯ menu, at the row's end (L59).
        let more = expected.then(|| {
            self.more_button(
                Item::Occurrence { tx: tx.clone() },
                &format!("{}, {}", self.who(&p.key), format_date(Some(&i.date))),
                cx,
            )
        });
        let bounds = self.row_bounds.clone();
        let n = self.items.len();
        let mut row = div()
            .id(SharedString::from(format!("bills-occ-{tx}")))
            .role(Role::ListBoxOption)
            .aria_label(spoken)
            .aria_position_in_set(ix + 1)
            .aria_size_of_set(n)
            .aria_selected(selected)
            .when(selected, |d| d.aria_active_descendant())
            .debug_selector({
                let tx = tx.clone();
                move || format!("bills-occ-{tx}")
            })
            .relative()
            .flex()
            .flex_col()
            .gap_1()
            .px_2()
            .py_1()
            .rounded_md()
            .border_1()
            .border_color(if focused {
                hsla(t.accent)
            } else {
                hsla(t.border)
            })
            .bg(hsla(t.raised))
            .when(selected, |d| d.bg(hsla(t.selected_row)))
            .when_some(tint, |d, c| d.bg(c))
            .on_a11y_action(AccessibleAction::Focus, {
                let this = cx.entity().downgrade();
                move |_, window, cx| {
                    this.update(cx, |this, cx| {
                        window.focus(&this.focus, cx);
                        this.select(ix, cx);
                    })
                    .ok();
                }
            })
            .when(selected, |d| {
                d.child(
                    canvas(move |b, _, _| bounds.set(Some(b)), |_, _, _, _| {})
                        .absolute()
                        .size_full(),
                )
            })
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap_1()
                    .child(
                        div()
                            .id(SharedString::from(format!("bills-occ-cells-{tx}")))
                            .debug_selector({
                                let tx = tx.clone();
                                move || format!("bills-occ-cells-{tx}")
                            })
                            .on_press(ui::pressed(cx, move |this, window, cx| {
                                window.focus(&this.focus, cx);
                                this.select(ix, cx);
                                if agent_panel::picking(cx).is_some() {
                                    this.open_selected(window, cx);
                                }
                            }))
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_wrap()
                            .gap_2()
                            .items_start()
                            .text_sm()
                            .child(
                                div()
                                    .w(date_w)
                                    .flex_shrink_0()
                                    .whitespace_nowrap()
                                    .flex()
                                    .flex_col()
                                    .children(was(prev("date").as_deref(), cx))
                                    .child(format_date(Some(&i.date)))
                                    .when(glow.is_some_and(|(g, _)| g.by_agent), |d| {
                                        d.child(div().flex().child(badge(
                                            agent.clone(),
                                            t.agent,
                                            cx,
                                        )))
                                    }),
                            )
                            .child(
                                div()
                                    .w(date_w)
                                    .flex_shrink_0()
                                    .whitespace_nowrap()
                                    .flex()
                                    .flex_col()
                                    .text_color(hsla(t.text_secondary))
                                    .children(was(prev("slot").as_deref(), cx))
                                    .child(format_date(i.occurrence_date.as_deref())),
                            )
                            .child(
                                div()
                                    .min_w(amount_w)
                                    .flex_shrink_0()
                                    .whitespace_nowrap()
                                    .flex()
                                    .flex_col()
                                    .items_end()
                                    .children(was(prev("amount").as_deref(), cx))
                                    .child(money(i.amount.as_deref())),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .gap_1()
                                    .children(was(
                                        prev("status").filter(|s| !s.is_empty()).as_deref(),
                                        cx,
                                    ))
                                    .when_some(occurrence_status(i), |d, s| {
                                        d.child(badge(
                                            s,
                                            if s == "overdue" {
                                                t.negative
                                            } else {
                                                t.text_secondary
                                            },
                                            cx,
                                        ))
                                    })
                                    .when_some(basis_badge(i), |d, b| {
                                        let colour = if b.starts_with("statement")
                                            || b == "closed statement"
                                        {
                                            t.positive
                                        } else if b == "pinned" {
                                            t.warning
                                        } else {
                                            t.text_secondary
                                        };
                                        d.child(badge(b, colour, cx))
                                    })
                                    // The certainty is a disclosure of what the estimate is
                                    // based on: information, so on the row, not in the menu.
                                    .when_some(i.certainty.as_ref(), |d, c| {
                                        let label = certainty_label(c);
                                        let open = p.details.contains(&tx);
                                        let t9 = tx.clone();
                                        d.child(tag(
                                            format!("bills-details-{tx}"),
                                            ui::button(
                                                format!("bills-details-{tx}"),
                                                format!("{} {label}", if open { "▾" } else { "▸" }),
                                            )
                                            .xsmall()
                                            .outline()
                                            .accessibility_label(format!(
                                                "{label}, {}",
                                                if open { "expanded" } else { "collapsed" }
                                            ))
                                            .on_press(
                                                ui::pressed(cx, move |this, _, cx| {
                                                    this.toggle_details(t9.clone(), cx)
                                                }),
                                            ),
                                        ))
                                    }),
                            )
                            .into_any_element(),
                    )
                    .children(more),
            );

        if expected {
            if p.waiting.as_deref() == Some(tx.as_str()) {
                row = row.child(status(
                    format!("bills-waiting-{tx}"),
                    "Waiting for review of the proposed match.",
                    cx,
                ));
            }
            row = row.child(self.occurrence_actions(p, i, window, cx));
        }
        if p.details.contains(&tx)
            && let Some(c) = &i.certainty
        {
            row = row.child(
                div().flex().flex_col().gap_1().children(
                    certainty_details(c)
                        .into_iter()
                        .map(|l| note(l, cx).text_xs()),
                ),
            );
        }
        row.into_any_element()
    }

    /// The occurrence's open form, if any: Override, Statement or Update evidence.
    fn occurrence_actions(
        &self,
        p: &Panel,
        i: &Instance,
        _window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let tx = i.transaction_id.clone();
        if let Some(s) = p.stating.as_ref().filter(|s| s.tx == tx) {
            return div()
                .on_action(
                    cx.listener(|this, _: &Dismiss, w, cx| {
                        this.cancel_form(Form::Statement, w, cx)
                    }),
                )
                .flex()
                .flex_wrap()
                .items_end()
                .gap_2()
                .child(field(
                    "Statement balance (as printed)",
                    text_input(
                        format!("bills-statement-balance-{tx}"),
                        "Statement balance (as printed)",
                        &s.balance,
                    )
                    .w(px(140.0)),
                    None,
                    cx,
                ))
                .child(field(
                    "Statement closing date",
                    text_input(
                        format!("bills-statement-closed-{tx}"),
                        "Statement closing date",
                        &s.closed,
                    )
                    .w(px(130.0)),
                    None,
                    cx,
                ))
                .child(field(
                    "Minimum payment due (optional)",
                    text_input(
                        format!("bills-statement-minimum-{tx}"),
                        "Minimum payment due (optional)",
                        &s.minimum,
                    )
                    .w(px(120.0)),
                    None,
                    cx,
                ))
                .child(tag(
                    "bills-statement-save",
                    ui::button("bills-statement-save", "Save")
                        .primary()
                        .on_press(ui::pressed(cx, |this, w, cx| this.save_statement(w, cx))),
                ))
                .child(tag(
                    "bills-statement-cancel",
                    ui::button("bills-statement-cancel", "Cancel")
                        .on_press(ui::pressed(cx, |this, w, cx| {
                            this.cancel_form(Form::Statement, w, cx)
                        })),
                ))
                .into_any_element();
        }
        if let Some(o) = p.editing.as_ref().filter(|o| o.tx == tx) {
            return div()
                .on_action(
                    cx.listener(|this, _: &Dismiss, w, cx| this.cancel_form(Form::Override, w, cx)),
                )
                .flex()
                .flex_wrap()
                .items_end()
                .gap_2()
                .child(field(
                    "Amount",
                    text_input(
                        format!("bills-override-amount-{tx}"),
                        "Override amount",
                        &o.amount,
                    )
                    .w(px(120.0)),
                    None,
                    cx,
                ))
                .child(field(
                    "Date",
                    text_input(
                        format!("bills-override-date-{tx}"),
                        "Override date",
                        &o.date,
                    )
                    .w(px(130.0)),
                    None,
                    cx,
                ))
                .child(tag(
                    "bills-override-save",
                    ui::button("bills-override-save", "Save")
                        .primary()
                        .on_press(ui::pressed(cx, |this, w, cx| this.save_override(w, cx))),
                ))
                .child(tag(
                    "bills-override-cancel",
                    ui::button("bills-override-cancel", "Cancel")
                        .on_press(ui::pressed(cx, |this, w, cx| {
                            this.cancel_form(Form::Override, w, cx)
                        })),
                ))
                .into_any_element();
        }
        let mut out = div().flex().flex_col().gap_1();
        if let Some(e) = p.evidence.as_ref().filter(|e| e.tx == tx) {
            let ready = !e.as_of.read(cx).value().trim().is_empty()
                && !e.note.read(cx).value().trim().is_empty();
            out = out.child(
                div()
                    .id("bills-evidence-form")
                    .role(Role::Group)
                    .aria_label("Update evidence")
                    .on_action(cx.listener(|this, _: &Dismiss, w, cx| {
                        this.cancel_form(Form::Evidence, w, cx)
                    }))
                    .flex()
                    .flex_col()
                    .gap_1()
                    .w(px(360.0))
                    .child(field("Dimension", tag("bills-evidence-dimension", e.dimension_choice.element("bills-evidence-dimension", "Evidence dimension", false)).w_full(), None, cx))
                    .child(field("Certainty", tag("bills-evidence-state", e.state_choice.element("bills-evidence-state", "Evidence certainty", false)).w_full(), None, cx))
                    .child(field("Source", tag("bills-evidence-source", e.source_choice.element("bills-evidence-source", "Evidence source", false)).w_full(), None, cx))
                    .child(field("As of", text_input("bills-evidence-as-of", "Evidence as of", &e.as_of), None, cx))
                    .child(field("Evidence", text_input("bills-evidence-note", "Evidence note", &e.note), None, cx))
                    .child(field(
                        "Value (leave blank to keep current)",
                        text_input("bills-evidence-value", "Evidence value", &e.value),
                        None,
                        cx,
                    ))
                    .child(note("Only this dimension of this occurrence changes. Confirmation does not post a transaction.", cx).text_xs())
                    // Save evidence and Cancel side by side (B5).
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .child(tag(
                                "bills-evidence-save",
                                ui::button(
                                    // A new element when it becomes enabled (see the form's Save).
                                    if ready { "bills-evidence-save" } else { "bills-evidence-save-off" },
                                    "Save evidence",
                                )
                                .primary()
                                .disabled(!ready)
                                .on_press(ui::pressed(cx, move |this, w, cx| {
                                    if ready {
                                        this.save_evidence(w, cx)
                                    }
                                })),
                            ))
                            .child(tag(
                                "bills-evidence-cancel",
                                ui::button("bills-evidence-cancel", "Cancel").on_press(
                                    ui::pressed(cx, |this, w, cx| {
                                        this.cancel_form(Form::Evidence, w, cx)
                                    }),
                                ),
                            )),
                    )
                    .when_some(e.error.clone(), |d, err| d.child(error("bills-evidence-error", err, cx)))
                    .when(e.saved, |d| d.child(status("bills-evidence-saved", "Evidence saved.", cx))),
            );
        }
        out.into_any_element()
    }
}

/// The occurrences' date and amount columns: at least 110 px (#11), measured from the UI font
/// at `text_sm` so a wide font keeps a date and a six-figure amount on one line (L52).
fn occurrence_widths(window: &Window, cx: &mut gpui::App) -> (gpui::Pixels, gpui::Pixels) {
    use crate::pages::columns::{Sample, Text, fit};
    (
        fit(Sample::Date, Text::SMALL, 110.0, window, cx),
        fit(Sample::Amount, Text::SMALL, 110.0, window, cx),
    )
}
