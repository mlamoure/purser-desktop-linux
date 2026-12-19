//! The Bills & income page's small pieces: a named choice ([`Choice`], gpui-component's
//! accessible `Select`), labelled fields, badges, and a tag the in-process walkthroughs find
//! controls by.

use crate::appearance::{hsla, tokens};
use crate::theme::Rgb;
use gpui::{
    AnyElement, App, Context, Div, Entity, IntoElement, ParentElement as _, Role, SharedString,
    Styled as _, Window, div, prelude::*,
};
use gpui_component::IndexPath;
use gpui_component::input::{Input, InputState};
use gpui_component::searchable_list::{SearchableListItem, SearchableVec};
use gpui_component::select::{Select, SelectEvent, SelectState};

/// One option of a choice: its value and its words.
#[derive(Clone, Debug, PartialEq)]
pub struct Opt {
    pub value: String,
    pub label: SharedString,
}

impl Opt {
    pub fn new(value: impl Into<String>, label: impl Into<SharedString>) -> Self {
        Opt {
            value: value.into(),
            label: label.into(),
        }
    }

    pub fn list(options: &[(&str, &str)]) -> Vec<Opt> {
        options.iter().map(|(v, l)| Opt::new(*v, *l)).collect()
    }
}

impl SearchableListItem for Opt {
    type Value = String;

    fn title(&self) -> SharedString {
        self.label.clone()
    }

    fn value(&self) -> &String {
        &self.value
    }

    /// The option's words as a named label: gpui-component's popup rows carry no accessible name
    /// of their own, so without it a screen reader hears empty items.
    fn render(&self, _: &mut Window, _: &mut App) -> impl IntoElement {
        div()
            .id(gpui::ElementId::Name(format!("opt-{}", self.value).into()))
            .role(Role::Label)
            .aria_label(self.label.clone())
            // A label's accessible name is its value (AccessKit reads static text from it).
            .aria_value(self.label.clone())
            .child(self.label.clone())
    }
}

type State = SelectState<SearchableVec<Opt>>;

/// A drop-down choice bound to one value. It reads as "Label, value" to a screen reader.
pub struct Choice {
    pub state: Entity<State>,
    options: Vec<Opt>,
}

impl Choice {
    /// `on_change` runs when the person chooses another option.
    pub fn new<T: 'static>(
        options: Vec<Opt>,
        value: &str,
        searchable: bool,
        window: &mut Window,
        cx: &mut Context<T>,
        on_change: impl Fn(&mut T, String, &mut Window, &mut Context<T>) + 'static,
    ) -> Self {
        let ix = options.iter().position(|o| o.value == value);
        let items = options.clone();
        let state = cx.new(|cx| {
            State::new(
                SearchableVec::new(items),
                ix.map(IndexPath::new),
                window,
                cx,
            )
            .searchable(searchable)
        });
        cx.subscribe_in(
            &state,
            window,
            move |this, _, ev: &SelectEvent<_>, w, cx| {
                if let SelectEvent::Confirm(Some(v)) = ev {
                    on_change(this, v.clone(), w, cx);
                }
            },
        )
        .detach();
        Choice { state, options }
    }

    /// Keep the options and the shown value in step with the form.
    pub fn sync(&mut self, options: Vec<Opt>, value: &str, window: &mut Window, cx: &mut App) {
        if options != self.options {
            self.options = options.clone();
            self.state.update(cx, |s, cx| {
                s.set_items(SearchableVec::new(options), window, cx)
            });
        }
        let current = self.state.read(cx).selected_value().cloned();
        if current.as_deref() != Some(value) {
            let v = value.to_string();
            self.state
                .update(cx, |s, cx| s.set_selected_value(&v, window, cx));
        }
    }

    /// Put the keyboard focus on the choice.
    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        self.state.update(cx, |s, cx| s.focus(window, cx));
    }

    pub fn value(&self, cx: &App) -> Option<String> {
        self.state.read(cx).selected_value().cloned()
    }

    pub fn element(
        &self,
        id: impl Into<SharedString>,
        label: &str,
        disabled: bool,
    ) -> Select<SearchableVec<Opt>> {
        let id: SharedString = id.into();
        Select::new(&self.state)
            .id(gpui::ElementId::Name(id))
            .accessibility_label(label.to_string())
            .placeholder("—")
            .disabled(disabled)
            .w_full()
    }
}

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
