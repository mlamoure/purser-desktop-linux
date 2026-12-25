//! Layout (DESIGN.md §17.4 "Layout"): tables use the width of the window; forms, settings and
//! reading text stop at about 48 rem, so a field is never 1,200 px wide and two things read
//! together stay together.
//!
//! ```ignore
//! use crate::kit::layout;
//! // A page whose list is the page: one scroll region, the header fixed above it.
//! layout::page("spending").child(header).child(layout::scroll("spending-body").child(table))
//! // A settings section: the reading width.
//! layout::reading().child(form)
//! ```

use gpui::{
    Div, ElementId, InteractiveElement as _, Rems, Stateful, StatefulInteractiveElement as _,
    Styled as _, div,
};

/// How wide forms, settings and reading text grow.
pub const READING_WIDTH: Rems = Rems(48.0);

/// A column that stops at the reading width ([`READING_WIDTH`]) and is narrower when the
/// window is.
pub fn reading() -> Div {
    div()
        .w_full()
        .max_w(READING_WIDTH)
        .min_w_0()
        .flex()
        .flex_col()
        .gap_3()
}

/// A page's body: the whole page area, its parts stacked with the page's spacing, as wide as
/// the window so tables can use it.
pub fn page(id: impl Into<ElementId>) -> Stateful<Div> {
    div()
        .id(id.into())
        .size_full()
        .min_w_0()
        .flex()
        .flex_col()
        .gap_3()
        .p_4()
}

/// The page's one scroll region (L55): it takes the height the fixed parts above leave.
pub fn scroll(id: impl Into<ElementId>) -> Stateful<Div> {
    div()
        .id(id.into())
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .gap_3()
}
