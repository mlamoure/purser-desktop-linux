//! The row editor's pieces, shared by every page that edits a transaction's category or lines:
//! the register (issue #7) and Needs attention's edit-then-accept forms (issue #26, L34).
//!
//! - [`CategoryPicker`]: the category choice (the web's `CategorySelect`): categories under
//!   their groups, "Securities trade" where it applies, the transfer targets. Its options are
//!   [`crate::register::category::options`].
//! - [`SplitEditor`]: a split's lines that add up to the row's amount ([`SplitDraft`]): each
//!   line's category or account, amount and memo, what is left to assign, Add line, Remove,
//!   Save (Ctrl+Enter), Remove the split, Cancel (Esc). It does not write: it emits
//!   [`SplitEditorEvent`] and the page that opened it sends the request (a transaction's split
//!   on the register, a suggestion's lines on Needs attention).
//!
//! The recurrence input those forms need is the Bills & income form's (`pages/bills/sheet`):
//! a recommended schedule's "Edit first" opens that form prefilled.

use crate::appearance::{hsla, tokens};
use crate::commands::{Dismiss, Send};
use crate::pages::bills::widgets::{Choice, Opt, note, tag, text_input};
use crate::register::category::{Offer, options};
use crate::register::forms::{SplitDraft, SplitLine};
use crate::register::wire::Named;
use crate::ui;
use gpui::{
    App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, IntoElement, Render, Role,
    Window, div, prelude::*,
};
use gpui_component::Disableable as _;
use gpui_component::button::ButtonVariants as _;
use gpui_component::input::{InputEvent, InputState};

/// The category choice.
pub struct CategoryPicker {
    pub choice: Choice,
}

impl CategoryPicker {
    #[allow(clippy::too_many_arguments)]
    pub fn new<T: 'static>(
        categories: &[Named],
        accounts: &[Named],
        account_path: &str,
        value: &str,
        offer: Offer,
        window: &mut Window,
        cx: &mut Context<T>,
        on_change: impl Fn(&mut T, String, &mut Window, &mut Context<T>) + 'static,
    ) -> Self {
        let opts = options(categories, accounts, account_path, value, offer)
            .into_iter()
            .map(|(v, l)| Opt::new(v, l))
            .collect();
        CategoryPicker {
            choice: Choice::new(opts, value, true, window, cx, on_change),
        }
    }

    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        self.choice.focus(window, cx);
    }

    pub fn value(&self, cx: &App) -> Option<String> {
        self.choice.value(cx)
    }

    pub fn element(&self, id: impl Into<gpui::SharedString>, label: &str) -> impl IntoElement {
        self.choice.element(id, label, false)
    }
}

/// What the split editor asks its page to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SplitEditorEvent {
    Save(SplitDraft),
    /// Remove the split: the row goes back to one category.
    Unsplit,
    Cancel,
}

struct LineWidgets {
    category: CategoryPicker,
    amount: Entity<InputState>,
    memo: Entity<InputState>,
}

/// A split's lines (the web's `SplitEditor`).
pub struct SplitEditor {
    draft: SplitDraft,
    /// The row was a split already (Remove the split is offered).
    was_split: bool,
    categories: Vec<Named>,
    accounts: Vec<Named>,
    account_path: String,
    currency: String,
    lines: Vec<LineWidgets>,
    focus: FocusHandle,
    pub busy: bool,
}

impl EventEmitter<SplitEditorEvent> for SplitEditor {}

impl SplitEditor {
    pub fn new(
        draft: SplitDraft,
        categories: Vec<Named>,
        accounts: Vec<Named>,
        account_path: String,
        currency: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let was_split = false;
        let mut this = SplitEditor {
            draft: SplitDraft::default(),
            was_split,
            categories,
            accounts,
            account_path,
            currency,
            lines: Vec::new(),
            focus: cx.focus_handle(),
            busy: false,
        };
        this.load(draft, window, cx);
        this
    }

    /// The saved lines arrived (a split row's detail).
    pub fn set_draft(&mut self, draft: SplitDraft, cx: &mut Context<Self>) {
        self.was_split = true;
        // The widgets are rebuilt on the next frame that has a window.
        self.draft = draft;
        self.lines.clear();
        cx.notify();
    }

    pub fn draft(&self) -> &SplitDraft {
        &self.draft
    }

    fn load(&mut self, draft: SplitDraft, window: &mut Window, cx: &mut Context<Self>) {
        self.draft = draft;
        self.lines.clear();
        for i in 0..self.draft.lines.len() {
            let w = self.widgets(i, window, cx);
            self.lines.push(w);
        }
        cx.notify();
    }

    fn widgets(&self, i: usize, window: &mut Window, cx: &mut Context<Self>) -> LineWidgets {
        let line = self.draft.lines[i].clone();
        let credit = crate::bills::rows::sign(&line.amount) > 0;
        let category = CategoryPicker::new(
            &self.categories,
            &self.accounts,
            &self.account_path,
            &line.category,
            Offer {
                credit,
                transfers: true,
                ..Offer::default()
            },
            window,
            cx,
            move |this: &mut Self, v, _, cx| {
                if let Some(l) = this.draft.lines.get_mut(i) {
                    l.category = v;
                }
                cx.notify();
            },
        );
        let text = |v: String, window: &mut Window, cx: &mut Context<Self>| {
            cx.new(|cx| {
                let mut s = InputState::new(window, cx);
                s.set_value(v, window, cx);
                s
            })
        };
        let amount = text(line.amount.clone(), window, cx);
        let memo = text(line.memo.clone(), window, cx);
        cx.subscribe_in(
            &amount,
            window,
            move |this, input, ev: &InputEvent, _, cx| {
                if let InputEvent::Change = ev {
                    let v = input.read(cx).value().to_string();
                    if let Some(l) = this.draft.lines.get_mut(i) {
                        l.amount = v;
                    }
                    cx.notify();
                }
            },
        )
        .detach();
        cx.subscribe_in(&memo, window, move |this, input, ev: &InputEvent, _, cx| {
            if let InputEvent::Change = ev {
                let v = input.read(cx).value().to_string();
                if let Some(l) = this.draft.lines.get_mut(i) {
                    l.memo = v;
                }
            }
        })
        .detach();
        LineWidgets {
            category,
            amount,
            memo,
        }
    }

    pub fn focus_first(&self, window: &mut Window, cx: &mut App) {
        match self.lines.first() {
            Some(l) => l.category.focus(window, cx),
            None => window.focus(&self.focus, cx),
        }
    }

    fn add_line(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.draft.add_line();
        let i = self.draft.lines.len() - 1;
        let w = self.widgets(i, window, cx);
        self.lines.push(w);
        cx.notify();
    }

    fn remove_line(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        let mut d = self.draft.clone();
        d.remove_line(i);
        self.load(d, window, cx);
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        if self.draft.problem().is_none() && !self.busy {
            cx.emit(SplitEditorEvent::Save(self.draft.clone()));
        }
    }

    /// The editor in words, for the walkthroughs and a screen reader.
    pub fn line_count(&self) -> usize {
        self.draft.lines.len()
    }

    /// Set a line as typing or choosing does (the in-process walkthroughs).
    pub fn set_line(
        &mut self,
        i: usize,
        line: SplitLine,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        while self.draft.lines.len() <= i {
            self.draft.lines.push(SplitLine::default());
        }
        self.draft.lines[i] = line;
        let d = self.draft.clone();
        self.load(d, window, cx);
    }
}

impl Render for SplitEditor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.lines.len() != self.draft.lines.len() {
            let d = self.draft.clone();
            self.load(d, window, cx);
        }
        let t = tokens(cx);
        let problem = self.draft.problem();
        let left = self.draft.left_words(&self.currency);
        let balanced = self.draft.left() == Some(0);
        let mut rows = div().flex().flex_col().gap_2();
        for (i, w) in self.lines.iter().enumerate() {
            let n = i + 1;
            rows = rows.child(
                div()
                    .id(("split-line", i))
                    .role(Role::Group)
                    .aria_label(format!("Line {n}"))
                    .flex()
                    .flex_col()
                    .gap_1()
                    .p_2()
                    .rounded_md()
                    .border_1()
                    .border_color(hsla(t.border))
                    .child(
                        tag(
                            format!("split-line-{i}-category"),
                            w.category.element(
                                format!("split-line-{i}-category"),
                                &format!("Line {n} category or account"),
                            ),
                        )
                        .w_full(),
                    )
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .child(text_input(
                                format!("split-line-{i}-amount"),
                                &format!("Line {n} amount"),
                                &w.amount,
                            ))
                            .child(text_input(
                                format!("split-line-{i}-memo"),
                                &format!("Line {n} memo"),
                                &w.memo,
                            )),
                    )
                    .when(self.draft.lines.len() > 2, |d| {
                        d.child(tag(
                            format!("split-line-{i}-remove"),
                            ui::button(
                                format!("split-line-{i}-remove"),
                                format!("Remove line {n}"),
                            )
                            .on_click(
                                cx.listener(move |this, _, w, cx| this.remove_line(i, w, cx)),
                            ),
                        ))
                    }),
            );
        }
        div()
            .id("split-editor")
            .role(Role::Group)
            .aria_label("Split")
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &Send, _, cx| this.save(cx)))
            .on_action(cx.listener(|_, _: &Dismiss, _, cx| cx.emit(SplitEditorEvent::Cancel)))
            .flex()
            .flex_col()
            .gap_3()
            .child(note(
                "One bank amount across categories and accounts. The lines must add up to the transaction's amount.",
                cx,
            ))
            .child(rows)
            .child(
                div()
                    .id("split-left")
                    .role(Role::Status)
                    .aria_label(left.clone())
                    .text_sm()
                    .text_color(hsla(if balanced { t.positive } else { t.warning }))
                    .child(left),
            )
            .when_some(problem, |d, p| d.child(note(p, cx)))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(tag(
                        "split-add-line",
                        ui::button("split-add-line", "Add line")
                            .on_click(cx.listener(|this, _, w, cx| this.add_line(w, cx))),
                    ))
                    .when(self.was_split, |d| {
                        d.child(tag(
                            "split-remove",
                            ui::button("split-remove", "Remove the split")
                                .on_click(cx.listener(|_, _, _, cx| cx.emit(SplitEditorEvent::Unsplit))),
                        ))
                    })
                    .child(tag(
                        if problem.is_none() { "split-save" } else { "split-save-off" },
                        ui::button(
                            if problem.is_none() { "split-save" } else { "split-save-off" },
                            "Save",
                        )
                        .primary()
                        .disabled(problem.is_some() || self.busy)
                        .on_click(cx.listener(|this, _, _, cx| this.save(cx))),
                    ))
                    .child(tag(
                        "split-cancel",
                        ui::button("split-cancel", "Cancel")
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(SplitEditorEvent::Cancel))),
                    )),
            )
    }
}
