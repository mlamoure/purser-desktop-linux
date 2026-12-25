//! Form fields (DESIGN.md §17.4 "Forms"; issue #81, L77): every field of every sheet.
//!
//! - [`Field`]: a label above its control, an optional "optional" mark, help words and an error
//!   line under it. A placeholder is only ever an example ("Corner Hardware"), never the label.
//! - [`Choice`] and [`Opt`]: a choice is a list, never typed text: `gpui-component`'s `Select`
//!   with named options; `searchable` makes it the searchable list for categories, accounts and
//!   holdings (the register's category choice, `pages::editor::CategoryPicker`, is one).
//! - [`money_input`] and [`money_problem`]: an amount, typed as a decimal string, right-aligned;
//!   never a float.
//! - [`segmented`]: one of two to four choices that fit side by side ("Money out" / "Money in"),
//!   a radio group whose chosen segment is raised.
//! - [`tag`]: the name the in-process walkthroughs find a control by.
//!
//! ```ignore
//! // A labelled text field with help and the error its save returned:
//! Field::new("add-payee", "Payee")
//!     .optional()
//!     .help("Who you paid, or who paid you.")
//!     .error(self.errors.get("payee").cloned())
//!     .child(text_input("add-payee-input", "Payee", &self.payee))
//! // Two choices side by side:
//! segmented("add-direction", "Direction", &DIRECTIONS, if money_in { "in" } else { "out" }, cx,
//!     |this: &mut Self, key, _, cx| { this.money_in = key == "in"; cx.notify() })
//! ```

use crate::appearance::{hsla, tokens};
use crate::kit::controls;
use crate::ui::{self, PressExt as _};
use gpui::TextAlign;
use gpui::{
    AnyElement, App, Context, Div, Entity, IntoElement, ParentElement, RenderOnce, Role,
    SharedString, Window, div, prelude::*,
};
use gpui_component::IndexPath;
use gpui_component::input::InputState;
use gpui_component::searchable_list::{SearchableListItem, SearchableVec};
use gpui_component::select::{Select, SelectEvent, SelectState};

/// Wrap a control so the in-process walkthroughs find it by name, keeping it at its own size in
/// a row that shrinks.
pub fn tag(name: impl Into<String>, el: impl IntoElement) -> Div {
    let name: String = name.into();
    div()
        .flex_shrink_0()
        .debug_selector(move || name.clone())
        .child(el)
}

/// A labelled field. See the module's doc comment.
#[derive(IntoElement)]
pub struct Field {
    id: SharedString,
    label: SharedString,
    optional: bool,
    help: Option<SharedString>,
    error: Option<SharedString>,
    children: Vec<AnyElement>,
}

impl Field {
    /// `id` names the field (its error line is `{id}-error`); `label` is what it asks for.
    pub fn new(id: impl Into<SharedString>, label: impl Into<SharedString>) -> Self {
        Field {
            id: id.into(),
            label: label.into(),
            optional: false,
            help: None,
            error: None,
            children: Vec::new(),
        }
    }

    /// Mark the field "optional" beside its label.
    pub fn optional(mut self) -> Self {
        self.optional = true;
        self
    }

    /// Words under the control: what the field is for, or the keys it takes.
    pub fn help(mut self, help: impl Into<SharedString>) -> Self {
        self.help = Some(help.into());
        self
    }

    /// The field's problem, said under it in the negative colour and announced (a failed save
    /// keeps the sheet open with this beside the field it concerns).
    pub fn error(mut self, error: Option<impl Into<SharedString>>) -> Self {
        self.error = error.map(Into::into);
        self
    }
}

impl ParentElement for Field {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements)
    }
}

impl RenderOnce for Field {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = tokens(cx);
        let err_id = format!("{}-error", self.id);
        let sel = self.id.to_string();
        div()
            .id(self.id.clone())
            .debug_selector(move || sel.clone())
            .role(Role::Group)
            .aria_label(self.label.clone())
            .w_full()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .flex()
                    .gap_1()
                    .text_sm()
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(hsla(t.text))
                    .child(self.label.clone())
                    .when(self.optional, |d| {
                        d.child(
                            div()
                                .font_weight(gpui::FontWeight::NORMAL)
                                .text_color(hsla(t.text_secondary))
                                .child("optional"),
                        )
                    }),
            )
            .children(self.children)
            .when_some(self.help, |d, h| {
                d.child(div().text_xs().text_color(hsla(t.text_secondary)).child(h))
            })
            .when_some(self.error, |d, e| {
                d.child(
                    div()
                        .id(SharedString::from(err_id.clone()))
                        .debug_selector(move || err_id.clone())
                        .role(Role::Alert)
                        .aria_label(e.clone())
                        .text_xs()
                        .text_color(hsla(t.negative))
                        .child(e),
                )
            })
    }
}

/// An amount's text field: right-aligned, `placeholder` an example ("38.40").
pub fn money_input(
    value: impl Into<SharedString>,
    placeholder: &str,
    window: &mut Window,
    cx: &mut App,
) -> Entity<InputState> {
    let value = value.into();
    let placeholder = placeholder.to_string();
    cx.new(|cx| {
        let mut s = InputState::new(window, cx).placeholder(placeholder);
        s.set_text_align(TextAlign::Right, cx);
        s.set_value(value, window, cx);
        s
    })
}

/// The sentence under an amount that is not one.
pub const AMOUNT_PROBLEM: &str = "Type an amount such as 38.40.";

/// What is wrong with a typed amount, or `None` for an amount (or an empty field: whether one
/// may be empty is the form's to say). A form with its own rule (a positive amount, a direction
/// beside it) checks that and shows [`AMOUNT_PROBLEM`].
pub fn money_problem(text: &str) -> Option<&'static str> {
    let s = text.trim();
    (!s.is_empty() && crate::money::Amount::parse(s).is_none()).then_some(AMOUNT_PROBLEM)
}

/// One of a few choices that fit side by side: a radio group of segments, the chosen one raised.
/// `options` are `(key, words)`; `on_select` gets the chosen key. Each segment is a button, so
/// Tab, Space and Enter reach it; its accessible state is the drawn one.
pub fn segmented<T: 'static>(
    id: &str,
    label: &str,
    options: &[(&'static str, &'static str)],
    selected: &str,
    cx: &Context<T>,
    on_select: impl Fn(&mut T, &'static str, &mut Window, &mut Context<T>) + Clone + 'static,
) -> gpui::Stateful<Div> {
    let mut segments = Vec::new();
    for (key, words) in options {
        let key = *key;
        let seg_id = format!("{id}-{key}");
        let f = on_select.clone();
        let b = controls::segment(seg_id.clone(), *words, key == selected, cx)
            .accessibility_label(format!("{label}: {words}"))
            .on_press(ui::pressed(cx, move |this, w, cx| f(this, key, w, cx)));
        segments.push((key == selected, tag(seg_id, b).into_any_element()));
    }
    div()
        .id(SharedString::from(id.to_string()))
        .debug_selector({
            let id = id.to_string();
            move || id.clone()
        })
        .role(Role::RadioGroup)
        .aria_label(label.to_string())
        // As wide as its segments, not as the form.
        .flex()
        .child(controls::segment_tray(segments, cx))
}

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
            self.show(value, window, cx);
        }
    }

    /// Whether `value` is one of the options.
    pub fn offers(&self, value: &str) -> bool {
        self.options.iter().any(|o| o.value == value)
    }

    /// Show `value` as chosen, without running `on_change`.
    pub fn show(&self, value: &str, window: &mut Window, cx: &mut App) {
        let v = value.to_string();
        self.state
            .update(cx, |s, cx| s.set_selected_value(&v, window, cx));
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
