//! Small shared widgets, so focus rings, accessible names and key caps look and behave the same
//! everywhere. Buttons are `gpui-component` buttons (focusable, Enter and Space, an accessible
//! name); use [`button`] so every one gets a name. The kinds of button, the link, tabs, the
//! segmented control, chips and pills are `kit::controls`.

use crate::appearance::{hsla, tokens};
use crate::commands::CommandId;
use crate::kit::controls::{self, Kind};
use gpui::{AccessibleAction, App, Div, ParentElement as _, Role, SharedString, Styled as _, div};
use gpui::{InteractiveElement, Stateful, StatefulInteractiveElement as _, Window};
use gpui_component::button::Button;
use gpui_component::checkbox::Checkbox;
use std::rc::Rc;

/// A button with a visible label that is also its accessible name: a bordered standard button
/// (DESIGN.md §17.4, `kit::controls`), or a quiet one when its label is a glyph ("×", "⋯", "?").
/// Choose the kind with `kit::controls::button` where the default is wrong.
pub fn button(id: impl Into<SharedString>, label: impl Into<SharedString>) -> Button {
    let label: SharedString = label.into();
    let kind = default_kind(&label);
    controls::button(id, label, kind)
}

/// A toolbar or row button: no border, a fill on hover (`kit::controls::Kind::Quiet`).
pub fn quiet_button(id: impl Into<SharedString>, label: impl Into<SharedString>) -> Button {
    controls::button(id, label, Kind::Quiet)
}

/// A button for a command: its label is the command's name, its accessible name adds the key
/// ("Ask, a"), so a screen reader hears the key and a mouse user sees the hint in the tooltip.
/// Bordered, as [`button`].
pub fn command_button(id: impl Into<SharedString>, label: &str, command: CommandId) -> Button {
    controls::command(id, label, command, default_kind(label))
}

/// [`command_button`] for a toolbar: quiet.
pub fn quiet_command_button(
    id: impl Into<SharedString>,
    label: &str,
    command: CommandId,
) -> Button {
    controls::command(id, label, command, Kind::Quiet)
}

/// A label of one or two symbols ("×", "⋯", "?") is a glyph button, quiet; words are bordered.
fn default_kind(label: &str) -> Kind {
    if label.chars().count() <= 2 && !label.chars().any(char::is_alphanumeric) {
        Kind::Quiet
    } else {
        Kind::Standard
    }
}

/// A key cap: `Ctrl+K`.
pub fn key_cap(key: impl Into<SharedString>, cx: &App) -> Div {
    let t = tokens(cx);
    div()
        .px_1()
        .rounded_sm()
        .border_1()
        .border_color(hsla(t.border))
        .bg(hsla(t.raised))
        .text_color(hsla(t.text_secondary))
        .text_xs()
        .child(key.into())
}

/// A heading with its level, for the accessibility tree and Orca's heading navigation.
pub fn heading(
    id: impl Into<SharedString>,
    level: usize,
    text: impl Into<SharedString>,
) -> Stateful<Div> {
    let text: SharedString = text.into();
    let id: SharedString = id.into();
    div()
        .id(gpui::ElementId::Name(id))
        .role(Role::Heading)
        .aria_level(level)
        .aria_label(text.clone())
        .child(text)
}

/// A muted, small section label (the sidebar's "Accounts").
pub fn section_label(text: impl Into<SharedString>, cx: &App) -> Div {
    let t = tokens(cx);
    div()
        .text_xs()
        .text_color(hsla(t.text_secondary))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .child(text.into())
}

/// The focus outline every focusable region draws when it holds the focus.
pub fn focus_border(focused: bool, cx: &App) -> gpui::Hsla {
    let t = tokens(cx);
    if focused {
        hsla(t.accent)
    } else {
        gpui::transparent_black()
    }
}

/// Wrap a control so the in-process pointer walkthroughs can find it by name
/// (`VisualTestContext::debug_bounds`; the selector is compiled away outside test builds), and
/// keep it at its own size in a row that shrinks.
pub fn tagged(name: &'static str, el: impl gpui::IntoElement) -> Div {
    div()
        .flex_shrink_0()
        .debug_selector(|| name.to_string())
        .child(el)
}

/// What a control does when it is pressed, shared by its click and its accessibility click.
pub type OnPress = Rc<dyn Fn(&mut Window, &mut App)>;

/// A control that can be clicked: a button, a checkbox, a clickable row.
pub trait Pressable: InteractiveElement + Sized {
    /// The control's own click handler (pointer, and Enter or Space on a focused control).
    fn on_pointer_press(self, handler: OnPress) -> Self;
}

impl Pressable for Button {
    fn on_pointer_press(self, handler: OnPress) -> Self {
        self.on_click(move |_, window, cx| handler(window, cx))
    }
}

impl Pressable for Checkbox {
    fn on_pointer_press(self, handler: OnPress) -> Self {
        self.on_click(move |_, window, cx| handler(window, cx))
    }
}

impl Pressable for Stateful<Div> {
    fn on_pointer_press(self, handler: OnPress) -> Self {
        self.on_click(move |_, window, cx| handler(window, cx))
    }
}

/// Run `handler` when the control is pressed by the pointer, by its keys, or by assistive
/// technology (a screen reader's or voice control's "click").
///
/// GPUI answers an accessibility click on an element without a listener of its own with a
/// synthetic mouse press at the centre of the element's last bounds. A control scrolled out of
/// its list's view is drawn clipped, so that press lands outside the list and the control
/// never hears it: a screen reader user pressing a button below the fold got nothing (#28).
/// The listener added here takes the accessibility click directly, wherever the control is.
/// Use it for every control inside a scrolled region.
pub fn on_press<E: Pressable>(el: E, handler: impl Fn(&mut Window, &mut App) + 'static) -> E {
    let handler: OnPress = Rc::new(handler);
    let a11y = handler.clone();
    A11y(el.on_pointer_press(handler))
        .on_a11y_action(AccessibleAction::Click, move |_, window, cx| {
            a11y(window, cx)
        })
        .0
}

/// [`on_press`] as a method, so a control's builder chain reads as it does with `on_click`:
/// `ui::button(…).on_press(ui::pressed(cx, |this, window, cx| …))`.
pub trait PressExt: Pressable {
    fn on_press(self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        on_press(self, handler)
    }
}

impl<E: Pressable> PressExt for E {}

/// A press handler that runs `f` on the view `cx` belongs to, as `cx.listener` does for a click.
/// A press on a switched-off control must be ignored by `f` itself: the accessibility click
/// reaches the listener whatever the control's state.
pub fn pressed<T: 'static>(
    cx: &gpui::Context<T>,
    f: impl Fn(&mut T, &mut Window, &mut gpui::Context<T>) + 'static,
) -> impl Fn(&mut Window, &mut App) + 'static {
    let this = cx.entity().downgrade();
    move |window, cx| {
        this.update(cx, |this, cx| f(this, window, cx)).ok();
    }
}

/// Gives any interactive element GPUI's accessibility-action listener: `gpui-component`'s
/// `Button` has the interactivity but does not implement `StatefulInteractiveElement`, where
/// `on_a11y_action` lives. The listener goes on the element's own node.
struct A11y<E>(E);

impl<E: InteractiveElement> InteractiveElement for A11y<E> {
    fn interactivity(&mut self) -> &mut gpui::Interactivity {
        self.0.interactivity()
    }
}

impl<E: InteractiveElement> gpui::StatefulInteractiveElement for A11y<E> {}

/// A small thing that explains itself (decision 210's tooltips, on Linux L57): a legend key, a
/// type icon. Its hint is its tooltip under the pointer, a card under it while it holds the
/// keyboard focus (a tooltip shows on hover only), and its accessible description. `focus` is
/// its tab stop (`cx.focus_handle().tab_stop(true)`), which the view keeps across frames; the
/// caller adds the content and, if it is pressed, its press.
pub fn hinted(
    id: impl Into<SharedString>,
    focus: &gpui::FocusHandle,
    hint: impl Into<SharedString>,
    window: &Window,
    cx: &App,
) -> Stateful<Div> {
    use gpui::prelude::FluentBuilder as _;
    let id: SharedString = id.into();
    let hint: SharedString = hint.into();
    let focused = focus.is_focused(window);
    let t = tokens(cx);
    let tip = hint.clone();
    let selector = id.to_string();
    div()
        .id(id.clone())
        .debug_selector(move || selector.clone())
        .track_focus(focus)
        .aria_description(hint.clone())
        .tooltip(move |w, cx| gpui_component::tooltip::Tooltip::new(tip.clone()).build(w, cx))
        .relative()
        .rounded_sm()
        .border_1()
        .border_color(focus_border(focused, cx))
        .when(focused, |d| {
            d.child(
                div().absolute().top_full().left_0().child(
                    gpui::deferred(
                        gpui::anchored().snap_to_window().child(
                            div()
                                .id(SharedString::from(format!("{id}-hint")))
                                .debug_selector({
                                    let id = id.clone();
                                    move || format!("{id}-hint")
                                })
                                .mt_1()
                                .px_2()
                                .py_1()
                                .max_w(gpui::px(320.0))
                                .rounded_md()
                                .border_1()
                                .border_color(hsla(t.border))
                                .bg(hsla(t.raised))
                                .shadow_md()
                                .text_xs()
                                .text_color(hsla(t.text))
                                .child(hint),
                        ),
                    )
                    .with_priority(2),
                ),
            )
        })
}

/// A desktop-themed group for related controls and readings. Leave scrolling
/// to the page so a long report cannot squeeze successive groups together.
pub fn surface(cx: &App) -> Div {
    let t = tokens(cx);
    div()
        .flex()
        .flex_col()
        .flex_shrink_0()
        .min_w_0()
        .gap_2()
        .p_3()
        .rounded_lg()
        .border_1()
        .border_color(hsla(t.border))
        .bg(hsla(t.raised))
}

/// Keep the value prominent while the unit, period or caveat travels with it.
pub fn metric(label: &str, value: impl Into<String>, detail: impl Into<String>, cx: &App) -> Div {
    use gpui::prelude::FluentBuilder as _;
    let detail = detail.into();
    surface(cx)
        .flex_1()
        .min_w(gpui::rems(11.))
        .child(section_label(label.to_owned(), cx))
        .child(
            div()
                .text_xl()
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .child(value.into()),
        )
        .when(!detail.is_empty(), |d| {
            d.child(
                div()
                    .text_xs()
                    .text_color(hsla(tokens(cx).text_secondary))
                    .child(detail),
            )
        })
}
