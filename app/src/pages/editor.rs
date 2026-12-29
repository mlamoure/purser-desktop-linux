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

mod backing;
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

    /// Whether the list has `value`.
    pub fn offers(&self, value: &str) -> bool {
        self.choice.offers(value)
    }

    /// Show `value` as chosen, without telling the form.
    pub fn show(&self, value: &str, window: &mut Window, cx: &mut App) {
        self.choice.show(value, window, cx);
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
    Release(&'static str, String),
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
    backing: backing::Backing,
    /// The row was a split already (Remove the split is offered).
    was_split: bool,
    categories: Vec<Named>,
    accounts: Vec<Named>,
    account_path: String,
    currency: String,
    lines: Vec<LineWidgets>,
    focus: FocusHandle,
    pub busy: bool,
    /// Remove the split asks first (A11): `Some` while the question is shown, with the focus
    /// on its Keep split.
    confirming_remove: Option<FocusHandle>,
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
            backing: Default::default(),
            was_split,
            categories,
            accounts,
            account_path,
            currency,
            lines: Vec::new(),
            focus: cx.focus_handle(),
            busy: false,
            confirming_remove: None,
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
                if let Some(l) = this.draft.lines.get_mut(i)
                    && l.category != v
                {
                    l.category = v;
                    this.reset_leg(i, true);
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
                    if let Some(l) = this.draft.lines.get_mut(i)
                        && l.amount != v
                    {
                        l.amount = v;
                        this.reset_leg(i, false);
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
        self.backing.lines.push(Default::default());
        let i = self.draft.lines.len() - 1;
        let w = self.widgets(i, window, cx);
        self.lines.push(w);
        cx.notify();
    }

    /// "Put the rest on Uncategorized": the line that has it takes what is left, or a new one.
    fn put_rest(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let before = self.draft.lines.len();
        let mut d = self.draft.clone();
        if !d.put_rest() {
            return;
        }
        if d.lines.len() > before {
            self.backing.lines.push(Default::default());
        } else if d.lines.len() < before
            && let Some(i) = self.draft.lines.iter().position(|l| !d.lines.contains(l))
        {
            self.remove_leg(i);
        }
        self.load(d, window, cx);
    }

    fn remove_line(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        let mut d = self.draft.clone();
        d.remove_line(i);
        if d.lines.len() != self.draft.lines.len() {
            self.remove_leg(i);
        }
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
        self.total_input(window, cx);
        // An account line's bank rows load as soon as it has an account and an amount, as the
        // web's (finding A13); a new amount or account reads them again.
        self.load_bank_rows(cx);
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
                    // Labelled fields (§17.4 "Forms"): the amount and the memo share a line,
                    // each with its share of the sheet's width.
                    .child(
                        crate::kit::field::Field::new(
                            format!("split-line-{i}-category-field"),
                            "Category or account",
                        )
                        .child(
                            tag(
                                format!("split-line-{i}-category"),
                                w.category.element(
                                    format!("split-line-{i}-category"),
                                    &format!("Line {n} category or account"),
                                ),
                            )
                            .w_full(),
                        ),
                    )
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .child(
                                div().w(gpui::relative(0.4)).flex_shrink_0().child(
                                    crate::kit::field::Field::new(
                                        format!("split-line-{i}-amount-field"),
                                        "Amount",
                                    )
                                    .child(text_input(
                                        format!("split-line-{i}-amount"),
                                        &format!("Line {n} amount"),
                                        &w.amount,
                                    )),
                                ),
                            )
                            .child(
                                div().flex_1().min_w_0().child(
                                    crate::kit::field::Field::new(
                                        format!("split-line-{i}-memo-field"),
                                        "Memo",
                                    )
                                    .optional()
                                    .child(text_input(
                                        format!("split-line-{i}-memo"),
                                        &format!("Line {n} memo"),
                                        &w.memo,
                                    )),
                                ),
                            ),
                    )
                    .child(self.leg(i, cx))
                    .when(self.draft.lines.len() > 2, |d| {
                        d.child(tag(
                            format!("split-line-{i}-remove"),
                            crate::kit::controls::button(
                                format!("split-line-{i}-remove"),
                                format!("Remove line {n}"),
                                crate::kit::controls::Kind::Quiet,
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
            .on_action(cx.listener(|this, _: &Dismiss, w, cx| {
                // Esc on the question keeps the split, as the web's does.
                if this.confirming_remove.is_some() {
                    this.keep_split(w, cx);
                } else {
                    cx.emit(SplitEditorEvent::Cancel)
                }
            }))
            .flex()
            .flex_col()
            .gap_3()
            .child(note(
                "One bank amount across categories and accounts. The lines must add up to the transaction's amount.",
                cx,
            ))
            .when_some(self.backing.total.as_ref(),|d,total|d.child(note("Transaction amount",cx)).child(text_input("split-total","Transaction amount",total)))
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
                    .when(self.draft.left().is_some_and(|u| u != 0), |d| {
                        d.child(tag(
                            "split-put-rest",
                            crate::kit::controls::button(
                                "split-put-rest",
                                "Put the rest on Uncategorized",
                                crate::kit::controls::Kind::Quiet,
                            )
                            .on_click(cx.listener(|this, _, w, cx| this.put_rest(w, cx))),
                        ))
                    })
                    .when(self.was_split && self.confirming_remove.is_none(), |d| {
                        d.child(tag(
                            "split-remove",
                            ui::button("split-remove", "Remove the split")
                                .tooltip("Back to one category; the bank transactions that backed account lines come back")
                                .on_click(cx.listener(|this, _, w, cx| this.ask_remove(w, cx))),
                        ))
                    })
                    .child(tag(
                        if problem.is_none() { "split-save" } else { "split-save-off" },
                        ui::button(
                            if problem.is_none() { "split-save" } else { "split-save-off" },
                            if self.backing.original_total.is_some(){"Review split edit"}else{"Save"},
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
            .when_some(self.confirming_remove.clone(), |d, keep| {
                d.child(
                    div()
                        .id("split-remove-question")
                        .debug_selector(|| "split-remove-question".to_string())
                        .role(Role::AlertDialog)
                        .aria_label(REMOVE_SPLIT_QUESTION)
                        .flex()
                        .flex_col()
                        .gap_2()
                        .p_2()
                        .rounded_md()
                        .border_1()
                        .border_color(hsla(t.negative))
                        .child(div().text_sm().child(REMOVE_SPLIT_QUESTION))
                        // The desktop's order (§17.5): the action's name on its button, Keep
                        // split as the Cancel that has the focus.
                        .child(crate::kit::dialog::buttons(
                            Some(
                                tag(
                                    "split-remove-confirm",
                                    ui::button("split-remove-confirm", "Remove split")
                                        .danger()
                                        .disabled(self.busy)
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.confirming_remove = None;
                                            cx.emit(SplitEditorEvent::Unsplit)
                                        })),
                                )
                                .into_any_element(),
                            ),
                            tag(
                                "split-keep",
                                ui::button("split-keep", "Keep split")
                                    .outline()
                                    .track_focus(&keep)
                                    .on_click(cx.listener(|this, _, w, cx| this.keep_split(w, cx))),
                            )
                            .into_any_element(),
                        ))
                )
            })
    }
}

/// The web's question before Remove split (`SplitEditor.tsx`, `confirmingRemove`).
pub const REMOVE_SPLIT_QUESTION: &str = "Remove this split? The row goes back to one category, Uncategorized, and the bank transactions that backed its account lines come back as they were.";

impl SplitEditor {
    /// Remove the split: ask first, the focus on Keep split (A11).
    fn ask_remove(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let keep = cx.focus_handle();
        window.focus(&keep, cx);
        self.confirming_remove = Some(keep);
        cx.notify();
    }

    /// Keep the split: the question goes, the focus back on the editor.
    fn keep_split(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.confirming_remove = None;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// Whether Remove split's question is shown.
    pub fn confirming_remove(&self) -> bool {
        self.confirming_remove.is_some()
    }
}
