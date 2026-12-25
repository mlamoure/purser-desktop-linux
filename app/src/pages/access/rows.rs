//! What the administration pages' tables share (Users, API tokens, Signed-in devices, Events,
//! Audit): the row's "⋯" button, which remembers where it was drawn so the menu opens under it
//! from the keyboard too (Enter, the Menu key, Shift+F10), and the row's focus.
use crate::{
    appearance::{hsla, tokens},
    kit::{
        controls::{self, Kind},
        field::tag,
        menu::At,
    },
    ui::{self, PressExt as _},
};
use gpui::{App, Bounds, Context, Div, Pixels, SharedString, Window, canvas, div, prelude::*};
use std::{cell::RefCell, collections::HashMap, rc::Rc};

/// Where each row's "⋯" was drawn last frame, by row index.
#[derive(Clone, Default)]
pub struct Anchors(Rc<RefCell<HashMap<usize, Bounds<Pixels>>>>);

impl Anchors {
    /// Under row `ix`'s "⋯", or at `fallback` when it was not drawn (scrolled away).
    pub fn below(&self, ix: usize, fallback: Bounds<Pixels>) -> At {
        At::Below(self.0.borrow().get(&ix).copied().unwrap_or(fallback))
    }

    /// The "⋯" at the end of row `ix`, named for assistive technology ("More actions for Kim"),
    /// whose press runs `open`.
    pub fn more<T: 'static>(
        &self,
        id: impl Into<String>,
        ix: usize,
        name: &str,
        cx: &Context<T>,
        open: impl Fn(&mut T, usize, &mut Window, &mut Context<T>) + 'static,
    ) -> Div {
        let id: String = id.into();
        let store = self.0.clone();
        let probe = canvas(
            move |bounds, _, _| {
                store.borrow_mut().insert(ix, bounds);
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full();
        div().relative().child(probe).child(tag(
            id.clone(),
            controls::button(SharedString::from(id), "⋯", Kind::Quiet)
                .accessibility_label(format!("More actions for {name}"))
                .on_press(ui::pressed(cx, move |this, w, cx| open(this, ix, w, cx))),
        ))
    }
}

/// A block of help words at the reading width, in the secondary colour.
pub fn help(words: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .max_w(crate::kit::layout::READING_WIDTH)
        .text_sm()
        .text_color(hsla(tokens(cx).text_secondary))
        .child(words.into())
}

/// A section's heading inside a page ("Connect a device").
pub fn section(id: &str, words: impl Into<SharedString>) -> gpui::Stateful<Div> {
    ui::heading(id.to_string(), 2, words)
        .text_lg()
        .font_weight(gpui::FontWeight::SEMIBOLD)
}

/// Text a person copies (a link, a code, a command): monospaced, wrapping anywhere, selectable
/// by its Copy button beside it.
pub fn code(id: &str, text: impl Into<SharedString>, cx: &App) -> gpui::Stateful<Div> {
    let t = tokens(cx);
    let text: SharedString = text.into();
    div()
        .id(SharedString::from(id.to_string()))
        .debug_selector({
            let id = id.to_string();
            move || id.clone()
        })
        .role(gpui::Role::Label)
        .aria_label(text.clone())
        .min_w_0()
        .px_2()
        .py_1p5()
        .rounded_md()
        .bg(hsla(t.status_line))
        .font_family(crate::fonts::monospace())
        .text_xs()
        .text_color(hsla(t.text))
        .child(text)
}

/// A Copy button: puts `text` on the clipboard and says so in its own label for a moment.
pub fn copy<T: 'static>(
    id: impl Into<String>,
    label: &'static str,
    text: String,
    cx: &Context<T>,
    on_copied: impl Fn(&mut T, &mut Context<T>) + 'static,
) -> Div {
    let id: String = id.into();
    tag(
        id.clone(),
        controls::button(SharedString::from(id), label, Kind::Standard).on_press(ui::pressed(
            cx,
            move |this, _, cx| {
                cx.write_to_clipboard(gpui::ClipboardItem::new_string(text.clone()));
                on_copied(this, cx);
            },
        )),
    )
}

/// A row's focus moved by `by` within `len` rows.
pub fn moved(focused: usize, by: isize, len: usize) -> usize {
    crate::kit::table::moved(focused, by, len)
}
