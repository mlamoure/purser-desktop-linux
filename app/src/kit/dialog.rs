//! The confirmation dialog and the desktop's button order (DESIGN.md §17.4 "Forms", §17.5;
//! issue #81, L79).
//!
//! Anything that deletes, voids, closes or cannot be undone asks first in [`Confirm`]: it names
//! what will happen in the web's words, starts on Cancel (L35), and its button carries the
//! action's name ("Delete", "Unlink", "Skip"), never "OK" or "Confirm". Esc, Cancel and a press
//! outside it keep things as they were.
//!
//! [`buttons`] puts a sheet's or a dialog's Cancel and action buttons in the running desktop's
//! order (§17.5): GNOME and the tiling desktops put Cancel first and the action at the trailing
//! edge; KDE Plasma puts the action first. Every footer uses it, so the order is the same
//! everywhere in the app.
//!
//! ```ignore
//! // The page keeps `confirm_cancel: FocusHandle` and focuses it as it opens the question.
//! kit::dialog::Confirm::new("register-confirm", "Delete this transaction? Purser keeps it in the history as void.")
//!     .action("Delete", true)
//!     .cancel_focus(&self.confirm_cancel)
//!     .on_answer(cx, |this, yes, window, cx| this.confirmed(yes, window, cx))
//!     .render(cx)
//! ```

use crate::appearance::{hsla, tokens};
use crate::commands::Dismiss;
use crate::kit::controls::{self, Kind};
use crate::kit::field::tag;
use crate::ui::PressExt as _;
use gpui::{
    AnyElement, App, Context, Div, FocusHandle, IntoElement, Role, SharedString, Window, div,
    prelude::*, px,
};
use gpui_component::button::Button;
use std::rc::Rc;

/// Where the action button sits beside Cancel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ButtonOrder {
    /// Cancel, then the action at the trailing edge (GNOME, tiling desktops).
    CancelFirst,
    /// The action, then Cancel (KDE Plasma).
    ActionFirst,
}

impl ButtonOrder {
    /// The order for `XDG_CURRENT_DESKTOP` (a `:`-separated list, as the session sets it).
    pub fn for_desktop(current_desktop: Option<&str>) -> ButtonOrder {
        if crate::fonts::is_plasma(current_desktop) {
            ButtonOrder::ActionFirst
        } else {
            ButtonOrder::CancelFirst
        }
    }

    /// The running desktop's order.
    pub fn current() -> ButtonOrder {
        ButtonOrder::for_desktop(std::env::var("XDG_CURRENT_DESKTOP").ok().as_deref())
    }
}

/// A footer's buttons in the desktop's order, at the trailing edge: `action` is the save or
/// the confirmed action, `cancel` Cancel or Close. With no action, Cancel alone.
pub fn buttons(action: Option<AnyElement>, cancel: AnyElement) -> Div {
    buttons_with(action, None, cancel)
}

/// [`buttons`] with a second way to finish (`other`), between the action and Cancel in either
/// order. The row wraps where a long label leaves no room.
pub fn buttons_with(
    action: Option<AnyElement>,
    other: Option<AnyElement>,
    cancel: AnyElement,
) -> Div {
    let row = div()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_end()
        .gap_2();
    match ButtonOrder::current() {
        ButtonOrder::ActionFirst => row.children(action).children(other).child(cancel),
        ButtonOrder::CancelFirst => row.child(cancel).children(other).children(action),
    }
}

type Answer = Rc<dyn Fn(bool, &mut Window, &mut App)>;

/// A question before an action that cannot be undone. See the module's doc comment.
pub struct Confirm {
    id: &'static str,
    words: SharedString,
    action: SharedString,
    destructive: bool,
    cancel_focus: Option<FocusHandle>,
    answer: Option<Answer>,
}

impl Confirm {
    /// `id` names the dialog (its buttons are `{id}-cancel` and `{id}-ok`); `words` say what will
    /// happen, in the web's words.
    pub fn new(id: &'static str, words: impl Into<SharedString>) -> Self {
        Confirm {
            id,
            words: words.into(),
            action: "Continue".into(),
            destructive: true,
            cancel_focus: None,
            answer: None,
        }
    }

    /// The action button's words (the action's name) and whether it destroys something (drawn
    /// in the negative colour).
    pub fn action(mut self, label: impl Into<SharedString>, destructive: bool) -> Self {
        self.action = label.into();
        self.destructive = destructive;
        self
    }

    /// The Cancel button's focus handle: the page focuses it as the dialog opens (L35).
    pub fn cancel_focus(mut self, focus: &FocusHandle) -> Self {
        self.cancel_focus = Some(focus.clone());
        self
    }

    /// What runs on the answer: `true` for the action, `false` for Cancel, Esc or a press
    /// outside.
    pub fn on_answer<T: 'static>(
        mut self,
        cx: &Context<T>,
        f: impl Fn(&mut T, bool, &mut Window, &mut Context<T>) + 'static,
    ) -> Self {
        let this = cx.entity().downgrade();
        self.answer = Some(Rc::new(move |yes, window, cx| {
            this.update(cx, |this, cx| f(this, yes, window, cx)).ok();
        }));
        self
    }

    pub fn render(self, cx: &App) -> AnyElement {
        let t = tokens(cx);
        let id = self.id;
        let answer = self.answer.unwrap_or_else(|| Rc::new(|_, _, _| {}));
        let (no, esc, yes, outside) = (
            answer.clone(),
            answer.clone(),
            answer.clone(),
            answer.clone(),
        );
        let cancel_id = format!("{id}-cancel");
        let ok_id = format!("{id}-ok");
        let mut cancel = controls::button(cancel_id.clone(), "Cancel", Kind::Standard);
        if let Some(f) = &self.cancel_focus {
            cancel = cancel.track_focus(f);
        }
        let cancel = tag(cancel_id, cancel.on_press(move |w, cx| no(false, w, cx)));
        let action: Button = controls::button(
            ok_id.clone(),
            self.action.clone(),
            if self.destructive {
                Kind::Destructive
            } else {
                Kind::Main
            },
        );
        let action = tag(ok_id, action.on_press(move |w, cx| yes(true, w, cx)));
        div()
            .id(SharedString::from(format!("{id}-scrim")))
            .absolute()
            .inset_0()
            .flex()
            .justify_center()
            .items_start()
            .pt(px(120.0))
            // The app's one scrim (the shell's and the sheets' dim): a shadow, not a theme colour.
            .bg(gpui::hsla(0.0, 0.0, 0.0, 0.35))
            .occlude()
            .on_click(move |_, w, cx| outside(false, w, cx))
            .child(
                div()
                    .id(id)
                    .debug_selector(move || id.to_string())
                    .role(Role::AlertDialog)
                    .aria_label(self.words.clone())
                    .on_action(move |_: &Dismiss, w, cx| esc(false, w, cx))
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .w(px(420.0))
                    .p_4()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .rounded_md()
                    .border_1()
                    .border_color(hsla(t.border))
                    .bg(hsla(t.raised))
                    .shadow_lg()
                    .child(div().child(self.words))
                    .child(buttons(
                        Some(action.into_any_element()),
                        cancel.into_any_element(),
                    )),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::ButtonOrder;

    #[test]
    fn kde_puts_the_action_first_and_every_other_desktop_cancel_first() {
        assert_eq!(
            ButtonOrder::for_desktop(Some("KDE")),
            ButtonOrder::ActionFirst
        );
        assert_eq!(
            ButtonOrder::for_desktop(Some("ubuntu:KDE")),
            ButtonOrder::ActionFirst
        );
        for d in [
            Some("GNOME"),
            Some("ubuntu:GNOME"),
            Some("sway"),
            Some("Hyprland"),
            None,
        ] {
            assert_eq!(
                ButtonOrder::for_desktop(d),
                ButtonOrder::CancelFirst,
                "{d:?}"
            );
        }
    }
}
