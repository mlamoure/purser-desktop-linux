//! The Bills & income page's small pieces: a named choice ([`Choice`], gpui-component's
//! accessible `Select`), labelled fields, badges, and a tag the in-process walkthroughs find
//! controls by.

use crate::appearance::{hsla, tokens};
use crate::theme::Rgb;
use gpui::{
    AnyElement, App, Div, Entity, IntoElement, ParentElement as _, Role, SharedString, Styled as _,
    div, prelude::*,
};
use gpui_component::input::{Input, InputState};

pub fn evidence_sources() -> Vec<Opt> {
    const SOURCES: [&str; 8] = [
        "history",
        "statement",
        "payroll",
        "invoice",
        "approval",
        "user",
        "agent",
        "other",
    ];

    SOURCES.iter().map(|s| Opt::new(*s, *s)).collect()
}

/// The choice pieces moved to the kit (issue #81); every page names them from there.
pub use crate::kit::field::{Choice, Opt};

/// Wrap a control so the in-process walkthroughs find it by name.
pub fn tag(name: impl Into<String>, el: impl IntoElement) -> Div {
    let name: String = name.into();
    div()
        .flex_shrink_0()
        .debug_selector(move || name.clone())
        .child(el)
}

/// A field: its label above the control, and help words below.
pub fn field(label: &str, control: impl IntoElement, help: Option<&str>, cx: &App) -> Div {
    let t = tokens(cx);
    div()
        .flex()
        .flex_col()
        .gap_1()
        .child(
            div()
                .text_sm()
                .text_color(hsla(t.text_secondary))
                .child(label.to_string()),
        )
        .child(control)
        .when_some(help, |d, h| {
            d.child(
                div()
                    .text_xs()
                    .text_color(hsla(t.text_secondary))
                    .child(h.to_string()),
            )
        })
}

/// A text field with its accessible name.
pub fn text_input(selector: impl Into<String>, label: &str, input: &Entity<InputState>) -> Div {
    tag(selector, Input::new(input).aria_label(label.to_string())).w_full()
}

/// A small badge ("overdue", "pinned", "active").
pub fn badge(text: impl Into<SharedString>, colour: Rgb, cx: &App) -> Div {
    let t = tokens(cx);
    let text: SharedString = text.into();
    div()
        .flex_shrink_0()
        .px_1()
        .rounded_sm()
        .border_1()
        .border_color(hsla(colour))
        .text_color(hsla(colour))
        .text_xs()
        .bg(hsla(t.raised))
        .child(text)
}

/// Muted words.
pub fn note(text: impl Into<SharedString>, cx: &App) -> Div {
    let t = tokens(cx);
    div()
        .text_sm()
        .text_color(hsla(t.text_secondary))
        .child(text.into())
}

/// An error, announced.
pub fn error(id: &'static str, text: impl Into<SharedString>, cx: &App) -> AnyElement {
    let t = tokens(cx);
    let text: SharedString = text.into();
    div()
        .id(id)
        .debug_selector(move || id.to_string())
        .role(Role::Alert)
        .aria_label(text.clone())
        .text_sm()
        .text_color(hsla(t.negative))
        .child(text)
        .into_any_element()
}

/// A polite status line, announced.
pub fn status(id: impl Into<SharedString>, text: impl Into<SharedString>, cx: &App) -> AnyElement {
    let t = tokens(cx);
    let text: SharedString = text.into();
    let id: SharedString = id.into();
    let sel = id.to_string();
    div()
        .id(gpui::ElementId::Name(id))
        .debug_selector(move || sel.clone())
        .role(Role::Status)
        .aria_label(text.clone())
        .text_sm()
        .text_color(hsla(t.text_secondary))
        .child(text)
        .into_any_element()
}

/// A value shown struck through: what a live change replaced.
pub fn was(old: Option<&str>, cx: &App) -> Option<Div> {
    let t = tokens(cx);
    old.map(|o| {
        div()
            .truncate()
            .line_through()
            .text_color(hsla(t.text_secondary))
            .child(o.to_string())
    })
}
