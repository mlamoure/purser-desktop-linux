//! One table (DESIGN.md §17.4 "Tables and lists", proposal K4): a list of like things is a
//! table. One header row; aligned columns; amounts and counts right-aligned in tabular figures;
//! a date or amount column measured in the UI font so it never wraps (L52, `pages::columns`);
//! a column of words that ends in an ellipsis at its maximum width, so the columns a person
//! reads together stay together; group heading rows with their subtotal; children indented
//! under their parent that open in place; the focused row highlighted; the row's "⋯" (or its
//! link) at its end; an empty state that says why; sorting by header where the caller asks.
//!
//! The table draws; the page keeps the state. The page owns the focused row, which rows are
//! open and the sort, and handles the keys on the element [`Table::render`] returns: it sets
//! the key context `List` (`List Tree` when rows open in place), so the registry's j/k, the
//! arrows, Home/End, Page Up/Down and Enter, and → and ← ([`crate::commands::TREE`]) reach the
//! page's `.on_action` handlers. It is built on the app's own rows rather than
//! `gpui-component`'s virtual table: most lists it is for have tens of rows, group rows and rows
//! that open in place. A list of like rows that can have thousands gives [`Table::lazy_rows`]
//! instead of [`Table::rows`]: its rows have one height and only those in view are drawn.
//!
//! ```ignore
//! use crate::kit::table::{Column, Row, Table};
//! let columns = vec![
//!     Column::words("category", "Category", rems(20.)),
//!     Column::fill("bar", ""),
//!     Column::number("share", "Share", rems(4.)),
//!     Column::amount("amount", "Amount").sortable(),
//! ];
//! let rows = groups.iter().enumerate().map(|(ix, g)| {
//!     Row::item(format!("cat-{ix}"), format!("{}, {}", g.name, g.amount))
//!         .open(g.has_children.then_some(g.open))      // ▸ / ▾ before the first cell
//!         .depth(0)
//!         .cell(g.name.clone()).cell(bar).cell(g.share.clone()).cell(g.amount.clone())
//!         .end(kit::controls::link(format!("tx-{ix}"), "Transactions"))
//!         .on_press(ui::pressed(cx, move |this, w, cx| this.focus_row(ix, w, cx)))
//! }).collect();
//! Table::new("where", "Spending by category", columns)
//!     .rows(rows)
//!     .focused(Some(self.focused))
//!     .track_focus(&self.focus)
//!     .empty("No spending in this period.")
//!     .render(window, cx)
//!     .on_action(cx.listener(|this, _: &SelectNext, _, cx| this.move_by(1, cx)))
//! ```

use crate::appearance::{hsla, tokens};
use crate::kit::sort_head::{Direction, sort_head};
use crate::pages::columns::{self, Sample, Text};
use crate::ui::{OnPress, PressExt as _};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AccessibleAction, AnyElement, App, Div, FocusHandle, FontFeatures, FontWeight,
    InteractiveElement as _, IntoElement, ParentElement as _, Rems, Role, ScrollHandle,
    SharedString, Stateful, StatefulInteractiveElement as _, Styled as _, UniformListScrollHandle,
    Window, div, px, rems, uniform_list,
};
use gpui_component::scroll::Scrollbar;
use gpui_component::{Icon, Sizable as _};
use gpui_kit_assets::IconName;
use std::rc::Rc;
use std::sync::Arc;

/// Where a column's contents sit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
    Start,
    /// Amounts and counts: right-aligned, in tabular figures.
    End,
}

/// How wide a column is.
#[derive(Clone, Copy, Debug)]
pub enum Width {
    /// The room the other columns leave.
    Fill,
    /// Words: shares the room, never wider than this; ends in an ellipsis.
    Words(Rems),
    /// Exactly this wide.
    Fixed(Rems),
    /// As wide as the widest text of its kind in the UI font, never narrower than the floor in
    /// pixels (L52).
    Measured(Sample, Text, f32),
}

/// A column: its key (for sorting), header, width and alignment.
#[derive(Clone, Debug)]
pub struct Column {
    pub key: &'static str,
    pub title: SharedString,
    pub width: Width,
    pub align: Align,
    pub sortable: bool,
}

impl Column {
    pub fn new(
        key: &'static str,
        title: impl Into<SharedString>,
        width: Width,
        align: Align,
    ) -> Self {
        Column {
            key,
            title: title.into(),
            width,
            align,
            sortable: false,
        }
    }

    /// Words that take the room the other columns leave.
    pub fn fill(key: &'static str, title: impl Into<SharedString>) -> Self {
        Self::new(key, title, Width::Fill, Align::Start)
    }

    /// Words, at most `max` wide.
    pub fn words(key: &'static str, title: impl Into<SharedString>, max: Rems) -> Self {
        Self::new(key, title, Width::Words(max), Align::Start)
    }

    /// Words that are never cut: exactly `width` wide, while the columns of [`Self::fill`] and
    /// [`Self::words`] give way beside it (a state pill; the name of a comparison's rows).
    pub fn whole(key: &'static str, title: impl Into<SharedString>, width: Rems) -> Self {
        Self::new(key, title, Width::Fixed(width), Align::Start)
    }

    /// A count, a share or a percent: right-aligned, `width` wide.
    pub fn number(key: &'static str, title: impl Into<SharedString>, width: Rems) -> Self {
        Self::new(key, title, Width::Fixed(width), Align::End)
    }

    /// An amount up to six figures, measured in the UI font.
    pub fn amount(key: &'static str, title: impl Into<SharedString>) -> Self {
        Self::new(
            key,
            title,
            Width::Measured(Sample::Amount, Text::BASE, 110.),
            Align::End,
        )
    }

    /// A balance up to seven figures, measured in the UI font.
    pub fn balance(key: &'static str, title: impl Into<SharedString>) -> Self {
        Self::new(
            key,
            title,
            Width::Measured(Sample::Balance, Text::BASE, 130.),
            Align::End,
        )
    }

    /// A date ("Sep 14, 2026"), measured in the UI font.
    pub fn date(key: &'static str, title: impl Into<SharedString>) -> Self {
        Self::new(
            key,
            title,
            Width::Measured(Sample::Date, Text::BASE, 96.),
            Align::Start,
        )
    }

    /// The header sorts by this column.
    pub fn sortable(mut self) -> Self {
        self.sortable = true;
        self
    }
}

/// What a row is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Item,
    /// A group's heading, with its subtotal in the amount column.
    Group,
    /// The total under the rows.
    Total,
}

/// One row: its cells in column order, and what it does.
pub struct Row {
    id: SharedString,
    kind: Kind,
    label: SharedString,
    depth: usize,
    open: Option<bool>,
    cells: Vec<AnyElement>,
    end: Option<AnyElement>,
    on_press: Option<OnPress>,
    on_toggle: Option<OnPress>,
    on_focus: Option<OnPress>,
    on_menu: Option<OnMenu>,
    tint: Option<gpui::Hsla>,
}

/// A right-click on a row: open its menu at the pointer.
pub type OnMenu = Rc<dyn Fn(gpui::Point<gpui::Pixels>, &mut Window, &mut App)>;

impl Row {
    /// A row with its element id and accessible name (the row in words: "Housing, 58%,
    /// $3,073.58").
    pub fn item(id: impl Into<SharedString>, label: impl Into<SharedString>) -> Self {
        Row {
            id: id.into(),
            kind: Kind::Item,
            label: label.into(),
            depth: 0,
            open: None,
            cells: Vec::new(),
            end: None,
            on_press: None,
            on_toggle: None,
            on_focus: None,
            on_menu: None,
            tint: None,
        }
    }

    /// A group heading.
    pub fn group(id: impl Into<SharedString>, label: impl Into<SharedString>) -> Self {
        Row {
            kind: Kind::Group,
            ..Row::item(id, label)
        }
    }

    /// The total row.
    pub fn total(id: impl Into<SharedString>, label: impl Into<SharedString>) -> Self {
        Row {
            kind: Kind::Total,
            ..Row::item(id, label)
        }
    }

    /// How deep under its parent: each level indents the first cell.
    pub fn depth(mut self, depth: usize) -> Self {
        self.depth = depth;
        self
    }

    /// `Some(open)` gives the row a disclosure (▸ closed, ▾ open) before its first cell.
    pub fn open(mut self, open: Option<bool>) -> Self {
        self.open = open;
        self
    }

    /// The next cell, in column order.
    pub fn cell(mut self, cell: impl IntoElement) -> Self {
        self.cells.push(cell.into_any_element());
        self
    }

    /// The row's "⋯" button or its link, at the row's end.
    pub fn end(mut self, el: impl IntoElement) -> Self {
        self.end = Some(el.into_any_element());
        self
    }

    /// A click on the row (or a screen reader's press): usually focus it and open it.
    pub fn on_press(mut self, f: OnPress) -> Self {
        self.on_press = Some(f);
        self
    }

    /// A click on the disclosure: open or close the row in place.
    pub fn on_toggle(mut self, f: OnPress) -> Self {
        self.on_toggle = Some(f);
        self
    }

    /// A screen reader moved its focus onto the row: usually focus the row without opening it.
    pub fn on_focus(mut self, f: OnPress) -> Self {
        self.on_focus = Some(f);
        self
    }

    /// A right-click on the row: its menu at the pointer, the same items as its "⋯".
    pub fn on_menu(mut self, f: OnMenu) -> Self {
        self.on_menu = Some(f);
        self
    }

    /// A background over the row's own (a live glow).
    pub fn tint(mut self, colour: Option<gpui::Hsla>) -> Self {
        self.tint = colour;
        self
    }
}

/// `.when(…)` on a row, for a cell only some tables have.
impl gpui::prelude::FluentBuilder for Row {}

/// What a header click does: sort by the column's key.
pub type OnSort = Rc<dyn Fn(&'static str, &mut Window, &mut App)>;

/// The rows of a list of thousands: how many, their one height, and how to build one.
struct Lazy {
    count: usize,
    height: Rems,
    scroll: UniformListScrollHandle,
    #[allow(clippy::type_complexity)]
    row: Box<dyn Fn(usize, &mut Window, &mut App) -> Row>,
}

/// A table, built per frame from the page's state.
pub struct Table {
    id: SharedString,
    label: SharedString,
    columns: Vec<Column>,
    rows: Vec<Row>,
    lazy: Option<Lazy>,
    heads: Vec<(&'static str, AnyElement)>,
    focused: Option<usize>,
    focus: Option<FocusHandle>,
    scroll: Option<ScrollHandle>,
    empty: Option<SharedString>,
    sort: Option<(&'static str, bool)>,
    on_sort: Option<OnSort>,
    end_width: Rems,
    selector: Option<&'static str>,
}

impl Table {
    /// `label` names the table to assistive technology ("Spending by category").
    pub fn new(
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        columns: Vec<Column>,
    ) -> Self {
        Table {
            id: id.into(),
            label: label.into(),
            columns,
            rows: Vec::new(),
            lazy: None,
            heads: Vec::new(),
            focused: None,
            focus: None,
            scroll: None,
            empty: None,
            sort: None,
            on_sort: None,
            end_width: rems(7.5),
            selector: None,
        }
    }

    pub fn rows(mut self, rows: Vec<Row>) -> Self {
        self.rows = rows;
        self
    }

    /// `count` like rows, each exactly `height` tall, of which only those in view are built (by
    /// `row`) and drawn. The rows are the page's one scroll region with its scroll bar.
    pub fn lazy_rows(
        mut self,
        count: usize,
        height: Rems,
        scroll: &UniformListScrollHandle,
        row: impl Fn(usize, &mut Window, &mut App) -> Row + 'static,
    ) -> Self {
        self.lazy = Some(Lazy {
            count,
            height,
            scroll: scroll.clone(),
            row: Box::new(row),
        });
        self
    }

    /// A control in place of the title of the column with this key (the box that ticks every
    /// row). It is a tab stop before the rows: the list, its keys and its focus are then the
    /// rows alone.
    pub fn head(mut self, key: &'static str, el: impl IntoElement) -> Self {
        self.heads.push((key, el.into_any_element()));
        self
    }

    /// The row the keys act on: highlighted, and the list's active descendant.
    pub fn focused(mut self, ix: Option<usize>) -> Self {
        self.focused = ix;
        self
    }

    /// The page's tab stop for the table (`cx.focus_handle().tab_stop(true)`).
    pub fn track_focus(mut self, focus: &FocusHandle) -> Self {
        self.focus = Some(focus.clone());
        self
    }

    /// Make the rows the page's one scroll region (L55); `scroll.scroll_to_item(ix)` then
    /// brings row `ix` into view.
    pub fn scroll(mut self, scroll: &ScrollHandle) -> Self {
        self.scroll = Some(scroll.clone());
        self
    }

    /// What an empty table says: why it is empty and what to do.
    pub fn empty(mut self, words: impl Into<SharedString>) -> Self {
        self.empty = Some(words.into());
        self
    }

    /// The column it is sorted by and whether descending; a click on a sortable header calls
    /// `on_sort` with its key (the page flips the direction on a second click).
    pub fn sort(mut self, sort: Option<(&'static str, bool)>, on_sort: OnSort) -> Self {
        self.sort = sort;
        self.on_sort = Some(on_sort);
        self
    }

    /// How wide the row's end (its "⋯" or link) is.
    pub fn end_width(mut self, width: Rems) -> Self {
        self.end_width = width;
        self
    }

    /// The rows' pointer paths for the in-process tests: `"{prefix}-{ix}"` (default
    /// `"{id}-row-{ix}"`).
    pub fn row_selector(mut self, prefix: &'static str) -> Self {
        self.selector = Some(prefix);
        self
    }

    /// The table as an element: header, rows (or the empty state). The page adds its key
    /// handlers to it.
    pub fn render(mut self, window: &Window, cx: &mut App) -> Stateful<Div> {
        let t = tokens(cx);
        let apart = !self.heads.is_empty();
        let widths: Vec<CellWidth> = self
            .columns
            .iter()
            .map(|c| match c.width {
                Width::Fill => CellWidth::Fill(None),
                Width::Words(max) => CellWidth::Fill(Some(max)),
                Width::Fixed(w) => CellWidth::Rems(w),
                Width::Measured(sample, text, floor) => {
                    CellWidth::Px(columns::fit(sample, text, floor, window, cx))
                }
            })
            .collect();
        let tree = self.rows.iter().any(|r| r.open.is_some() || r.depth > 0);

        // The header row.
        let mut header = div()
            .flex()
            .items_center()
            .gap_3()
            .px_2()
            .pb_1()
            .border_b_1()
            .border_color(hsla(t.border))
            .text_sm()
            .text_color(hsla(t.text_secondary));
        for (ix, (col, width)) in self.columns.iter().zip(&widths).enumerate() {
            let control = self.heads.iter().position(|(key, _)| *key == col.key);
            let title: AnyElement = match (&self.on_sort, col.sortable) {
                _ if control.is_some() => self.heads.remove(control.expect("just found")).1,
                (Some(on_sort), true) => {
                    let sorted = self.sort.filter(|(k, _)| *k == col.key).map(|(_, desc)| {
                        if desc {
                            Direction::Descending
                        } else {
                            Direction::Ascending
                        }
                    });
                    let on_sort = on_sort.clone();
                    let key = col.key;
                    sort_head(
                        format!("{}-sort-{}", self.id, col.key),
                        &col.title,
                        &col.title,
                        sorted,
                    )
                    .on_press(move |w, cx| on_sort(key, w, cx))
                    .into_any_element()
                }
                _ => div().child(col.title.clone()).into_any_element(),
            };
            // The first header lines up with the first cells, past their disclosure.
            let cell = cell_box(width, col.align)
                .when(ix == 0 && tree, |d| d.pl(rems(1.25)))
                .child(title);
            header = header.child(cell);
        }
        header = header.child(div().w(self.end_width).flex_shrink_0());

        // The rows.
        let lazy = self.lazy.take();
        let n = match &lazy {
            Some(l) => l.count,
            None => self.rows.iter().filter(|r| r.kind == Kind::Item).count(),
        };
        let lines = Lines {
            table_id: self.id.clone(),
            selector: self.selector,
            cells: self
                .columns
                .iter()
                .map(|c| c.align)
                .zip(widths)
                .map(|(align, width)| (width, align))
                .collect(),
            end_width: self.end_width,
            tree,
            focused: self.focused,
            count: lazy.as_ref().map_or(self.rows.len(), |l| l.count),
        };
        let mut body = div()
            .id(format!("{}-rows", self.id))
            .flex()
            .flex_col()
            .min_w_0();
        if let Some(scroll) = &self.scroll {
            body = body
                .track_scroll(scroll)
                .overflow_y_scroll()
                .flex_1()
                .min_h_0();
        }
        let fills = self.scroll.is_some() || lazy.is_some();
        match lazy.filter(|l| l.count > 0) {
            Some(Lazy {
                count,
                height,
                scroll,
                row,
            }) => {
                let bar = Scrollbar::vertical(&scroll).id(format!("{}-scrollbar", self.id));
                body = body.flex_1().min_h_0().relative().child(
                    uniform_list(
                        SharedString::from(format!("{}-lines", self.id)),
                        count,
                        move |range, window, cx| {
                            range
                                .map(|ix| {
                                    let row = row(ix, window, cx);
                                    lines.draw(ix, row, cx).w_full().h(height).overflow_hidden()
                                })
                                .collect::<Vec<_>>()
                        },
                    )
                    .track_scroll(&scroll)
                    .flex_1(),
                );
                body = body.child(bar);
            }
            None => {
                for (ix, row) in self.rows.into_iter().enumerate() {
                    body = body.child(lines.draw(ix, row, cx));
                }
            }
        }
        if n == 0
            && let Some(words) = self.empty.clone()
        {
            body = body.child(
                div()
                    .id(format!("{}-empty", self.id))
                    .role(Role::Status)
                    .aria_label(words.clone())
                    .p_2()
                    .text_sm()
                    .text_color(hsla(t.text_secondary))
                    .child(words),
            );
        }

        let label = self.label.clone();
        let focus = self.focus.clone();
        let as_list = move |d: Stateful<Div>| {
            let d = d
                .role(if tree { Role::Tree } else { Role::ListBox })
                .aria_label(label)
                .key_context(if tree { "List Tree" } else { "List" });
            match &focus {
                Some(focus) => d.track_focus(focus),
                None => d,
            }
        };
        let table = div()
            .id(self.id.clone())
            .flex()
            .flex_col()
            .min_w_0()
            .when(fills, |d| d.flex_1().min_h_0())
            .child(header);
        if apart {
            table.child(as_list(body))
        } else {
            as_list(table).child(body)
        }
    }
}

/// What every line of one table shares.
struct Lines {
    table_id: SharedString,
    selector: Option<&'static str>,
    cells: Vec<(CellWidth, Align)>,
    end_width: Rems,
    tree: bool,
    focused: Option<usize>,
    count: usize,
}

impl Lines {
    /// Row `ix` as an element.
    fn draw(&self, ix: usize, row: Row, cx: &App) -> Stateful<Div> {
        let t = tokens(cx);
        let focused = self.focused == Some(ix);
        let name = match self.selector {
            Some(prefix) => format!("{prefix}-{ix}"),
            None => format!("{}-row-{ix}", self.table_id),
        };
        let mut line = div()
            .id(SharedString::from(format!("{}-{}", self.table_id, row.id)))
            .debug_selector(move || name.clone())
            .role(if self.tree {
                Role::TreeItem
            } else {
                Role::ListBoxOption
            })
            .aria_label(row.label.clone())
            .aria_selected(focused)
            .when(focused, |d| d.aria_active_descendant())
            .aria_position_in_set(ix + 1)
            .aria_size_of_set(self.count)
            .when(self.tree, |d| d.aria_level(row.depth + 1))
            .when_some(row.open, |d, open| d.aria_expanded(open))
            .flex()
            .items_center()
            .gap_3()
            .px_2()
            .min_h(rems(2.25))
            // In a scrolled region a row keeps its height; the region scrolls instead.
            .flex_shrink_0()
            .rounded_sm()
            .when(row.kind == Kind::Item, |d| {
                d.border_b_1().border_color(hsla(t.border))
            })
            .when(row.kind == Kind::Group, |d| {
                d.mt_2()
                    .bg(hsla(t.status_line))
                    .font_weight(FontWeight::SEMIBOLD)
            })
            .when(row.kind == Kind::Total, |d| {
                d.font_weight(FontWeight::SEMIBOLD)
                    .border_t_1()
                    .border_color(hsla(t.border))
            })
            .when_some(row.tint, |d, c| d.bg(c))
            .when(focused, |d| d.bg(hsla(t.selected_row)))
            .hover(move |s| s.bg(hsla(t.selected_row)));
        if let Some(press) = row.on_press.clone() {
            line = line.cursor_pointer().on_press(move |w, cx| press(w, cx));
        }
        if let Some(menu) = row.on_menu.clone() {
            line = line.on_mouse_down(gpui::MouseButton::Right, move |e, w, cx| {
                cx.stop_propagation();
                menu(e.position, w, cx)
            });
        }
        if let Some(focus) = row.on_focus.clone() {
            line = line.on_a11y_action(AccessibleAction::Focus, move |_, w, cx| focus(w, cx));
        }
        let mut cells = row.cells.into_iter();
        for (cx_ix, (width, align)) in self.cells.iter().enumerate() {
            let mut cell = cell_box(width, *align);
            if cx_ix == 0 && self.tree {
                let indent = rems(1.25 * row.depth as f32);
                let disclosure: AnyElement = match (row.open, row.on_toggle.clone()) {
                    (Some(open), toggle) => {
                        let icon = Icon::new(if open {
                            IconName::ChevronDown
                        } else {
                            IconName::ChevronRight
                        })
                        .small();
                        let mark = div()
                            .id(SharedString::from(format!(
                                "{}-{}-toggle",
                                self.table_id, row.id
                            )))
                            .flex_shrink_0()
                            .w(rems(1.25))
                            .text_color(hsla(t.text_secondary))
                            .child(icon);
                        match toggle {
                            Some(f) => mark
                                .cursor_pointer()
                                .on_click(move |_, w, cx| {
                                    cx.stop_propagation();
                                    f(w, cx)
                                })
                                .into_any_element(),
                            None => mark.into_any_element(),
                        }
                    }
                    (None, _) => div().flex_shrink_0().w(rems(1.25)).into_any_element(),
                };
                cell = cell.pl(indent).child(disclosure);
            }
            if let Some(content) = cells.next() {
                cell = cell.child(content);
            }
            line = line.child(cell);
        }
        line.child(
            div()
                .w(self.end_width)
                .flex_shrink_0()
                .flex()
                .justify_end()
                .children(row.end),
        )
    }
}

enum CellWidth {
    Fill(Option<Rems>),
    Rems(Rems),
    Px(gpui::Pixels),
}

fn tabular() -> FontFeatures {
    FontFeatures(Arc::new(vec![("tnum".into(), 1)]))
}

fn cell_box(width: &CellWidth, align: Align) -> Div {
    let d = div().flex().items_center().min_w_0();
    let d = match width {
        // A word column asks for its maximum and no more; a filling column asks for 10 rem and
        // takes what is left. When the row is short of room, all of them give way together.
        CellWidth::Fill(Some(max)) => d
            .flex_grow(0.)
            .flex_shrink(1.)
            .flex_basis(*max)
            .max_w(*max)
            .overflow_hidden()
            .whitespace_nowrap()
            .text_ellipsis(),
        CellWidth::Fill(None) => d
            .flex_grow(1.)
            .flex_shrink(1.)
            .flex_basis(rems(10.))
            .min_w(rems(3.))
            .overflow_hidden()
            .whitespace_nowrap()
            .text_ellipsis(),
        CellWidth::Rems(w) => d.w(*w).flex_shrink_0(),
        CellWidth::Px(w) => d.w(*w).flex_shrink_0().whitespace_nowrap(),
    };
    match align {
        Align::Start => d,
        Align::End => d.justify_end().text_right().font_features(tabular()),
    }
}

/// A share bar: how much of the whole a row is, in the accent on a track (decorative; the share
/// is in its own column in words).
pub fn share_bar(width_pct: u32, cx: &App) -> Div {
    let t = tokens(cx);
    div()
        .w_full()
        .h(px(8.))
        .rounded_full()
        .bg(hsla(t.border))
        .overflow_hidden()
        .child(
            div()
                .h_full()
                .rounded_full()
                .bg(hsla(t.accent))
                .w(gpui::relative(width_pct.min(100) as f32 / 100.)),
        )
}

/// How wide `text` is in the UI font at `size` (a column of the same words in every row, such as
/// a link's): at least `floor`, which also stands where nothing is shaped (the test platform).
pub fn text_width(text: &str, size: Rems, floor: Rems, window: &Window, cx: &App) -> Rems {
    use gpui_component::ActiveTheme as _;
    let size_px = size.to_pixels(window.rem_size());
    let run = gpui::TextRun {
        len: text.len(),
        font: gpui::font(cx.theme().font_family.clone()),
        color: gpui::Hsla::default(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let shaped = window
        .text_system()
        .shape_line(SharedString::from(text.to_string()), size_px, &[run], None)
        .width;
    // The button's own padding around its label.
    rems((shaped / window.rem_size() + 1.25).max(floor.0))
}

/// The next focused row after a move of `by` rows (negative is up) in `len` rows, clamped.
pub fn moved(focused: usize, by: isize, len: usize) -> usize {
    if len == 0 {
        return 0;
    }
    (focused as isize + by).clamp(0, len as isize - 1) as usize
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moves_clamp_to_the_rows() {
        assert_eq!(moved(0, -1, 5), 0);
        assert_eq!(moved(3, 1, 5), 4);
        assert_eq!(moved(4, 1, 5), 4);
        assert_eq!(moved(2, 10, 5), 4);
        assert_eq!(moved(2, -10, 5), 0);
        assert_eq!(moved(0, 1, 0), 0);
    }
}
