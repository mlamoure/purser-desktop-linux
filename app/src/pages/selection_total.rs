//! How many transactions are selected and what they add up to (server #1590, L126): one view
//! that Search's and Transactions' selection bar and the register's status line show, so the
//! words are the same: `12 selected · -$418.20 · 2 not added`.
//!
//! The page says what is selected ([`SelectionTotal::show`]) and when its list changed
//! ([`SelectionTotal::again`]). The count shows at once; the total is the server's, asked for
//! once the selection settles. Until its answer the figure of the selection before is dimmed.
//! Select All (`Ctrl+A`, or the button beside the count) takes every row the filters match, to
//! add them up: Change category…, Inspect and Ask take rows chosen one by one.

use super::account::{send, sentence};
use crate::appearance::{hsla, tokens};
use crate::kit::controls::{self, Kind};
use crate::register::Backend;
use crate::report;
use crate::totals::{self, Picked, Totals};
use crate::ui::{self, PressExt as _};
use gpui::{Context, EventEmitter, FocusHandle, Role, Task, Window, div, prelude::*};
use std::time::Duration;

/// Until the first total comes (the web's words).
const ADDING: &str = "Adding up…";

/// The total is asked for once the selection rests this long.
pub const SETTLE: Duration = Duration::from_millis(150);

pub struct SelectionTotal {
    picked: Picked,
    /// `GET /transactions`'s query for the page's list.
    query: Vec<(String, String)>,
    /// How many rows the list has, once read.
    rows: Option<usize>,
    /// Offer Clear once every row is selected (a page without a Clear of its own).
    clears: bool,
    backend: Option<Backend>,
    answer: Option<Totals>,
    failed: Option<String>,
    /// `answer` is of the selection before.
    stale: bool,
    /// The selection's number: an answer for an older one is dropped.
    round: u64,
    timer: Option<Task<()>>,
    /// The request for this selection is on its way.
    asking: bool,
    /// The list changed since it was sent.
    changed: bool,
    /// The tab stop of "2 not added", or of the reason there is no total.
    why: FocusHandle,
}

/// The button beside the count was pressed.
pub enum Press {
    SelectAll,
    Clear,
}

impl EventEmitter<Press> for SelectionTotal {}

impl SelectionTotal {
    pub fn new(clears: bool, cx: &mut Context<Self>) -> Self {
        SelectionTotal {
            picked: Picked::default(),
            query: Vec::new(),
            rows: None,
            clears,
            backend: None,
            answer: None,
            failed: None,
            stale: false,
            round: 0,
            timer: None,
            asking: false,
            changed: false,
            why: cx.focus_handle().tab_stop(true),
        }
    }

    /// The page's selection now, in its list of `rows` rows read with `query`.
    pub(crate) fn show(
        &mut self,
        picked: Picked,
        query: Vec<(String, String)>,
        rows: Option<usize>,
        backend: Option<Backend>,
        cx: &mut Context<Self>,
    ) {
        self.backend = backend;
        self.query = query;
        if self.rows != rows {
            self.rows = rows;
            cx.notify();
        }
        if self.picked == picked {
            return;
        }
        self.picked = picked;
        self.stale = true;
        self.round += 1;
        self.asking = false;
        self.timer = None;
        if self.is_empty() {
            self.answer = None;
            self.failed = None;
        }
        self.again(cx);
        cx.notify();
    }

    /// The list changed: ask for the same selection again. Changes that keep coming neither put
    /// the request off nor send another before the last one is answered.
    pub(crate) fn again(&mut self, cx: &mut Context<Self>) {
        if self.asking {
            self.changed = true;
            return;
        }
        if self.is_empty() || self.timer.is_some() {
            return;
        }
        self.timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SETTLE).await;
            this.update(cx, |this, cx| this.ask(cx)).ok();
        }));
    }

    fn ask(&mut self, cx: &mut Context<Self>) {
        self.timer = None;
        let Some(backend) = self.backend.clone() else {
            return;
        };
        self.asking = true;
        self.changed = false;
        let round = self.round;
        let (path, body) = totals::request(&self.picked, &self.query);
        send(
            backend,
            "POST",
            path,
            Some(body),
            cx,
            move |this: &mut Self, answer, cx| {
                if this.round != round {
                    return;
                }
                this.asking = false;
                this.stale = false;
                this.failed = None;
                match totals::read(answer) {
                    Ok(answer) => this.answer = answer,
                    Err(e) => {
                        this.answer = None;
                        this.failed = Some(sentence(&e));
                    }
                }
                report::event(
                    cx,
                    "selection_total",
                    serde_json::json!({"all": this.picked.all, "words": this.words()}),
                );
                if this.changed {
                    this.again(cx);
                }
                cx.notify();
            },
        );
    }

    pub fn is_empty(&self) -> bool {
        self.picked.is_empty() || (self.picked.all && self.selected() == 0)
    }

    fn selected(&self) -> usize {
        match self.picked.all {
            true => self.rows.unwrap_or(0).saturating_sub(self.picked.ids.len()),
            false => self.picked.ids.len(),
        }
    }

    /// Every row of the list, none taken out.
    fn everything(&self) -> bool {
        self.picked.all && self.picked.ids.is_empty()
    }

    /// The button beside the count: `Select All 120`, then Clear.
    pub fn button(&self) -> Option<String> {
        match self.everything() {
            true => self.clears.then(|| "Clear".to_string()),
            false => self
                .rows
                .map(|n| format!("Select All {}", crate::register::window::thousands(n))),
        }
    }

    /// The first total is on its way.
    fn waiting(&self) -> bool {
        self.stale && self.answer.is_none() && self.failed.is_none()
    }

    /// The figure is of the selection before (dimmed).
    pub fn is_stale(&self) -> bool {
        self.stale && self.answer.is_some()
    }

    fn count(&self) -> String {
        let n = crate::register::window::thousands(self.selected());
        match self.everything() {
            true => format!("All {n} selected"),
            false => format!("{n} selected"),
        }
    }

    /// What it shows, as one line.
    pub fn words(&self) -> String {
        let mut parts = vec![self.count()];
        if let Some(a) = &self.answer {
            parts.extend(a.amounts());
            parts.extend(a.not_added());
        } else if self.failed.is_some() {
            parts.push("—".into());
        } else if self.waiting() {
            parts.push(ADDING.into());
        }
        parts.join(" · ")
    }

    /// As a screen reader says it. A figure being asked for again is left out: the new one is
    /// announced when it comes.
    fn spoken(&self) -> String {
        let mut parts = vec![self.count()];
        if let Some(a) = self.answer.as_ref().filter(|_| !self.stale) {
            parts.extend(a.spoken());
            parts.extend(a.not_added());
        }
        parts.join(", ")
    }
}

impl Render for SelectionTotal {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = tokens(cx);
        let figure = match &self.answer {
            Some(a) => Some(a.amounts().join(" · ")),
            None => self.waiting().then(|| ADDING.to_string()),
        };
        let why = match (&self.answer, &self.failed) {
            (Some(a), _) => a.not_added().map(|n| (n, totals::NOT_ADDED.to_string())),
            (None, Some(e)) => Some((
                "—".to_string(),
                format!("Could not add up the selection: {e}"),
            )),
            _ => None,
        };
        let figure_colour = if self.stale {
            hsla(t.text_secondary).opacity(0.6)
        } else {
            hsla(t.text)
        };
        let dot = || div().text_color(hsla(t.text_secondary)).child("·");
        div()
            .id("selection-total")
            .debug_selector(|| "selection-total".to_string())
            .flex()
            .flex_shrink_0()
            .items_center()
            .gap_1()
            .whitespace_nowrap()
            .text_color(hsla(t.text))
            .child(
                div()
                    .id("selection-total-words")
                    .role(Role::Status)
                    .aria_label(self.spoken())
                    .flex()
                    .gap_1()
                    .child(
                        div()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(self.count()),
                    )
                    .when_some(figure.filter(|f| !f.is_empty()), |d, f| {
                        d.child(dot())
                            .child(div().text_color(figure_colour).child(f))
                    }),
            )
            .when_some(why, |d, (words, hint)| {
                let name = if self.failed.is_some() {
                    "No total".to_string()
                } else {
                    words.clone()
                };
                d.child(dot()).child(
                    ui::hinted("selection-not-added", &self.why, hint, window, cx)
                        .role(Role::Label)
                        .aria_label(name.clone())
                        // A label's accessible name is its value (AccessKit reads static text
                        // from it).
                        .aria_value(name)
                        .text_color(hsla(t.text_secondary))
                        .child(words),
                )
            })
            .when_some(self.button(), |d, words| {
                let every = self.everything();
                d.child(ui::tagged(
                    "select-all",
                    controls::button("select-all", words, Kind::Quiet).on_press(ui::pressed(
                        cx,
                        move |_, _, cx| {
                            cx.emit(if every {
                                Press::Clear
                            } else {
                                Press::SelectAll
                            })
                        },
                    )),
                ))
            })
    }
}
