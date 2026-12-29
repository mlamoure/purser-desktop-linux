//! The side sheet: every form (DESIGN.md §17.3, §17.4 "Forms"; issue #81, L77). Bills & income's
//! schedule form (L35), the register's row forms (L47) and Add transaction draw through it.
//!
//! What every sheet does, so no form has to remember it:
//! - its title names what it changes ("Add transaction · Checking");
//! - the body scrolls (or, with [`Sheet::list`], a list at its end does, under parts that stay
//!   in view); the footer (its notes, the error, Save and Cancel in the desktop's order,
//!   `kit::dialog::buttons`) stays in view;
//! - Ctrl+Enter saves (the `Send` command) and Esc cancels (`Dismiss`), from any field in it;
//!   Enter in a text field the form lists in [`Sheet::next_on_enter`] moves to the next control;
//! - a Save that cannot save yet is drawn switched off under another element id (assistive
//!   technology fixes an object's interfaces when it first sees it, DESIGN.md §16);
//! - the page beside it stays visible and live: [`Sheet::beside`] takes its own column in a
//!   row (Bills & income), [`Sheet::over_page`] lies over the page's right side (the register,
//!   which keeps its width beneath).
//!
//! The view that owns the sheet keeps two things across frames: the sheet's [`FocusHandle`]
//! (for the keys when no field has the focus) and a [`Return`], which remembers where the focus
//! was when the sheet opened and gives it back when it closes. The view puts the focus in the
//! first field as it opens the sheet. A failed save keeps the sheet open: give the message to
//! the field it concerns (`kit::field::Field::error`), or to [`Sheet::error`] when it concerns
//! the whole form.
//!
//! ```ignore
//! // Opening: remember where the focus was, then focus the first field.
//! self.add_return.remember(window, cx);
//! self.date.update(cx, |d, cx| d.focus(window, cx));
//! // Drawing:
//! Sheet::new("add-form", "Add transaction")
//!     .context(account_name)
//!     .focus(&self.add_focus)
//!     .child(Field::new("add-date-field", "Date").child(self.date.clone()))
//!     .note(help_words)
//!     .error(self.add_error.clone())
//!     .save("Save", can_save, busy)
//!     .on_save(ui::pressed(cx, |this, w, cx| this.save_add(w, cx)))
//!     .on_cancel(ui::pressed(cx, |this, w, cx| this.close_add(w, cx)))
//!     .over_page()
//!     .render(cx)
//! // Closing: `self.add_return.restore(&self.focus, window, cx)`.
//! ```

use crate::appearance::{hsla, tokens};
use crate::commands::{Dismiss, Send};
use crate::kit::controls::{self, Kind};
use crate::kit::dialog::buttons_with;
use crate::kit::field::tag;
use crate::kit::notice::{self, Notice};
use crate::ui::{self, PressExt as _};
use gpui::{
    AnyElement, App, Div, FocusHandle, IntoElement, Pixels, Role, ScrollHandle, SharedString,
    Stateful, Window, div, prelude::*, px,
};
use gpui_component::Disableable as _;
use std::rc::Rc;

/// The sheet's usual width: room for a label and a field, the page beside it keeping its own.
pub const WIDTH: f32 = 440.0;

type Handler = Rc<dyn Fn(&mut Window, &mut App)>;

/// Where the focus was before a sheet (or a menu or dialog) opened, to give it back on close.
#[derive(Default)]
pub struct Return(Option<FocusHandle>);

impl Return {
    /// Remember the focused element (call before moving the focus into the sheet).
    pub fn remember(&mut self, window: &Window, cx: &App) {
        self.0 = window.focused(cx);
    }

    /// Give the focus back to where it was, or to `fallback` (the page's list) when that element
    /// is gone.
    pub fn restore(&mut self, fallback: &FocusHandle, window: &mut Window, cx: &mut App) {
        match self.0.take() {
            Some(origin) => {
                window.focus(&origin, cx);
                if !origin.is_focused(window) {
                    window.focus(fallback, cx);
                }
            }
            None => window.focus(fallback, cx),
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Placement {
    Beside,
    OverPage,
}

/// A form's side sheet. See the module's doc comment.
pub struct Sheet {
    id: SharedString,
    buttons: SharedString,
    title: SharedString,
    context: Option<SharedString>,
    subtitle: Option<SharedString>,
    focus: Option<FocusHandle>,
    scroll: Option<ScrollHandle>,
    body: Vec<AnyElement>,
    list: Option<AnyElement>,
    notes: Vec<AnyElement>,
    error: Option<SharedString>,
    save: Option<(SharedString, bool, bool)>,
    other: Option<(SharedString, bool, Handler)>,
    /// The action closes or ends something (Close account): the destructive button.
    destructive: bool,
    cancel: SharedString,
    on_save: Option<Handler>,
    on_cancel: Option<Handler>,
    placement: Placement,
    width: Pixels,
    fields: Vec<FocusHandle>,
}

impl gpui::prelude::FluentBuilder for Sheet {}

impl Sheet {
    /// `id` is the sheet's element id and walkthrough name; its buttons are `{id}-save` and
    /// `{id}-cancel`, its error line `{id}-error`, unless [`Sheet::buttons`] names them.
    pub fn new(id: impl Into<SharedString>, title: impl Into<SharedString>) -> Self {
        let id: SharedString = id.into();
        Sheet {
            buttons: id.clone(),
            id,
            title: title.into(),
            context: None,
            subtitle: None,
            focus: None,
            scroll: None,
            body: Vec::new(),
            list: None,
            notes: Vec::new(),
            error: None,
            save: None,
            other: None,
            destructive: false,
            cancel: "Cancel".into(),
            on_save: None,
            on_cancel: None,
            placement: Placement::Beside,
            width: px(WIDTH),
            fields: Vec::new(),
        }
    }

    /// The prefix of the buttons' and the error line's names (`{prefix}-save`,
    /// `{prefix}-cancel`, `{prefix}-error`).
    pub fn buttons(mut self, prefix: impl Into<SharedString>) -> Self {
        self.buttons = prefix.into();
        self
    }

    /// What the form changes, after its title: "Add transaction · Checking".
    pub fn context(mut self, context: impl Into<SharedString>) -> Self {
        self.context = Some(context.into());
        self
    }

    /// A line under the title (the row a row form changes: "Corner Hardware · $38.40 · Dec 24").
    pub fn subtitle(mut self, subtitle: impl Into<SharedString>) -> Self {
        self.subtitle = Some(subtitle.into()).filter(|s: &SharedString| !s.is_empty());
        self
    }

    /// The sheet's own focus handle (the view keeps it), so Ctrl+Enter and Esc work while no
    /// field holds the focus.
    pub fn focus(mut self, focus: &FocusHandle) -> Self {
        self.focus = Some(focus.clone());
        self
    }

    /// Keep the body's scroll position across frames.
    pub fn scroll(mut self, scroll: &ScrollHandle) -> Self {
        self.scroll = Some(scroll.clone());
        self
    }

    /// A part of the body (fields, groups, words), top to bottom.
    pub fn child(mut self, el: impl IntoElement) -> Self {
        self.body.push(el.into_any_element());
        self
    }

    /// A list that ends the body and takes the height the other parts leave. It scrolls by itself
    /// (`kit::table::Table::scroll`) and they stay in view.
    pub fn list(mut self, el: impl IntoElement) -> Self {
        self.list = Some(el.into_any_element());
        self
    }

    /// A line in the footer above the buttons: the form's summary, what blocks saving.
    pub fn note(mut self, el: impl IntoElement) -> Self {
        self.notes.push(el.into_any_element());
        self
    }

    /// The failed save's message for the whole form, announced.
    pub fn error(mut self, error: Option<impl Into<SharedString>>) -> Self {
        self.error = error.map(Into::into);
        self
    }

    /// The save button: its words ("Save", "Create", "Void"), whether it can save now, and
    /// whether a save is running (it reads "Saving…" and is switched off).
    /// Draw the action as the destructive button: the sheet itself is the question, naming
    /// what will happen (Close account).
    pub fn destructive(mut self, destructive: bool) -> Self {
        self.destructive = destructive;
        self
    }

    pub fn save(mut self, label: impl Into<SharedString>, enabled: bool, busy: bool) -> Self {
        self.save = Some((label.into(), enabled, busy));
        self
    }

    /// A second way to finish, a standard button between Save and Cancel (`{id}-other`): its
    /// words, whether it can be pressed now and what it does. As Save's, its handler must ignore
    /// a press while it is switched off.
    pub fn other(
        mut self,
        label: impl Into<SharedString>,
        enabled: bool,
        f: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        self.other = Some((label.into(), enabled, Rc::new(f)));
        self
    }

    /// The cancel button's words when the sheet only shows something ("Close").
    pub fn cancel_label(mut self, label: impl Into<SharedString>) -> Self {
        self.cancel = label.into();
        self
    }

    /// What Save and Ctrl+Enter do. It must ignore a press while it cannot save: an
    /// accessibility press reaches a switched-off button.
    pub fn on_save(mut self, f: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_save = Some(Rc::new(f));
        self
    }

    /// What Cancel and Esc do.
    pub fn on_cancel(mut self, f: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_cancel = Some(Rc::new(f));
        self
    }

    /// A column of its own beside the page, in a row (the page narrows to make room).
    pub fn beside(mut self) -> Self {
        self.placement = Placement::Beside;
        self
    }

    /// Over the page's right side; the page keeps its width beneath (the parent is `relative`).
    pub fn over_page(mut self) -> Self {
        self.placement = Placement::OverPage;
        self
    }

    /// The sheet's single-line text fields (their focus handles): Enter in one moves to the next
    /// control, as Tab does (§17.4). A choice or a button keeps its own Enter.
    pub fn next_on_enter(mut self, fields: impl IntoIterator<Item = FocusHandle>) -> Self {
        self.fields.extend(fields);
        self
    }

    pub fn width(mut self, width: Pixels) -> Self {
        self.width = width;
        self
    }

    pub fn render(self, cx: &App) -> Stateful<Div> {
        let t = tokens(cx);
        let noop: Handler = Rc::new(|_, _| {});
        let on_save = self.on_save.unwrap_or_else(|| noop.clone());
        let on_cancel = self.on_cancel.unwrap_or(noop);
        let label = match &self.context {
            Some(c) => format!("{} · {c}", self.title),
            None => self.title.to_string(),
        };
        let label = match &self.subtitle {
            Some(s) => format!("{label}: {s}"),
            None => label,
        };
        let prefix = self.buttons.clone();
        let destructive = self.destructive;
        let action = self.save.clone().map(|(words, enabled, busy)| {
            let ok = enabled && !busy;
            let sid = if ok {
                format!("{prefix}-save")
            } else {
                format!("{prefix}-save-off")
            };
            let f = on_save.clone();
            tag(
                sid.clone(),
                controls::button(
                    sid,
                    if busy { "Saving…".into() } else { words },
                    if destructive {
                        Kind::Destructive
                    } else {
                        Kind::Main
                    },
                )
                .disabled(!ok)
                .tooltip("Ctrl+Enter")
                .on_press(move |w, cx| f(w, cx)),
            )
            .into_any_element()
        });
        let other = self.other.clone().map(|(words, enabled, f)| {
            // Another element id while switched off, as Save.
            let oid = if enabled {
                format!("{prefix}-other")
            } else {
                format!("{prefix}-other-off")
            };
            tag(
                oid.clone(),
                controls::button(oid, words, Kind::Standard)
                    .disabled(!enabled)
                    .on_press(move |w, cx| f(w, cx)),
            )
            .into_any_element()
        });
        let cancel = {
            let f = on_cancel.clone();
            let cid = format!("{prefix}-cancel");
            tag(
                cid.clone(),
                controls::button(cid, self.cancel.clone(), Kind::Standard)
                    .tooltip("Esc")
                    .on_press(move |w, cx| f(w, cx)),
            )
            .into_any_element()
        };
        let error = self.error.clone().map(|e| {
            let eid = format!("{prefix}-error");
            // A refusal the person can fix brings its action (§17.4 "Feedback").
            if notice::offers_sign_in(&e) {
                return Notice::error(eid, e).into_any_element();
            }
            div()
                .id(SharedString::from(eid.clone()))
                .debug_selector(move || eid.clone())
                .role(Role::Alert)
                .aria_label(e.clone())
                .text_sm()
                .text_color(hsla(t.negative))
                .child(e)
                .into_any_element()
        });
        let footer = div()
            .flex_none()
            .flex()
            .flex_col()
            .gap_2()
            .px_4()
            .py_3()
            .border_t_1()
            .border_color(hsla(t.border))
            .children(self.notes)
            .children(error)
            .child(buttons_with(action, other, cancel));
        let header = div()
            .flex_none()
            .flex()
            .flex_col()
            .gap_1()
            .px_4()
            .pt_4()
            .pb_2()
            .child(
                ui::heading(format!("{}-title", self.id), 2, self.title.clone())
                    .flex()
                    .gap_2()
                    .text_lg()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(hsla(t.text))
                    .when_some(self.context.clone(), |d, c| {
                        d.child(
                            div()
                                .font_weight(gpui::FontWeight::NORMAL)
                                .text_color(hsla(t.text_secondary))
                                .child(format!("· {c}")),
                        )
                    }),
            )
            .when_some(self.subtitle.clone(), |d, s| {
                d.child(div().text_sm().text_color(hsla(t.text_secondary)).child(s))
            });
        let body_id = format!("{}-body", self.id);
        let mut body = div()
            .id(SharedString::from(body_id))
            .flex_1()
            .min_h_0()
            .px_4()
            .py_2();
        let parts = div().flex().flex_col().gap_3().children(self.body);
        body = match self.list {
            None => body.overflow_y_scroll().child(parts),
            Some(list) => body
                .flex()
                .flex_col()
                .gap_3()
                .child(parts.flex_none())
                .child(div().flex_1().min_h_0().flex().flex_col().child(list)),
        };
        if let Some(s) = &self.scroll {
            body = body.track_scroll(s);
        }
        let id = self.id.clone();
        let sel = id.to_string();
        let (save_key, cancel_key) = (on_save.clone(), on_cancel);
        let fields = self.fields;
        let mut sheet = div()
            .id(id)
            .debug_selector(move || sel.clone())
            .role(Role::Dialog)
            .aria_label(label)
            .on_action(move |_: &Dismiss, w, cx| cancel_key(w, cx))
            .on_action(move |_: &Send, w, cx| save_key(w, cx))
            // The Send command's key belongs to text fields; here it saves from a list, a button
            // or the sheet itself too. In a field the command has already taken the key.
            .on_key_down(move |ev: &gpui::KeyDownEvent, w, cx| {
                if ev.keystroke.key == "enter"
                    && ev.keystroke.modifiers == gpui::Modifiers::control()
                {
                    cx.stop_propagation();
                    on_save(w, cx);
                }
            })
            .capture_key_down(move |ev: &gpui::KeyDownEvent, w, cx| {
                let m = ev.keystroke.modifiers;
                let plain = !(m.control || m.alt || m.shift || m.platform);
                if ev.keystroke.key == "enter" && plain && fields.iter().any(|f| f.is_focused(w)) {
                    cx.stop_propagation();
                    w.focus_next(cx);
                }
            })
            .occlude()
            .w(self.width)
            .flex_shrink_0()
            .flex()
            .flex_col()
            .bg(hsla(t.raised))
            .border_l_1()
            .border_color(hsla(t.border));
        if let Some(f) = &self.focus {
            sheet = sheet.track_focus(f);
        }
        sheet = match self.placement {
            Placement::Beside => sheet.h_full(),
            // Never wider than the page it lies over.
            Placement::OverPage => sheet
                .max_w_full()
                .absolute()
                .top_0()
                .right_0()
                .bottom_0()
                .shadow_lg(),
        };
        sheet.child(header).child(body).child(footer)
    }
}
