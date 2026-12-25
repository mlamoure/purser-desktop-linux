//! A row's or a button's menu (DESIGN.md §17.3, §17.4 "Menus and selection"; issue #81, L78).
//!
//! One menu for the ⋯ button, a right-click, the Menu key and Shift+F10 (the `OpenMenu`
//! command): the same items wherever it opens. [`Menu`] is the state the page keeps while it is
//! open (its items, the highlighted one, its focus and where the focus goes back to);
//! [`Menu::render`] draws it.
//!
//! - It opens where it fits: under its button or row, and above it when there is no room
//!   below (above a control at the foot of a column, [`At::Above`]); at the pointer for a
//!   right-click; never outside the window (a menu taller than the window scrolls).
//! - j/k, the arrows, Home and End move; Enter or a click chooses; Esc, a press outside it or
//!   choosing closes it and gives the focus back to its row (or the control it came from).
//! - Each item shows its key at the trailing edge; a destructive item is drawn in the negative
//!   colour after a separator.
//!
//! The items and what they do stay the page's: `K` is the page's own item type.
//!
//! ```ignore
//! // Opening from the ⋯ button (its bounds) or a right-click (the pointer):
//! let items = vec![
//!     Item::new(Entry::Edit, "edit", "Edit…").key("e"),
//!     Item::new(Entry::End, "end", "End…").destructive(),
//! ];
//! let menu = Menu::open(items, At::Below(button_bounds), window, cx)
//!     .named("row-menu", format!("More actions for {name}"));
//! self.menu = Some(menu);
//! // Drawing (beside the page's content):
//! .children(self.menu.as_ref().map(|m| {
//!     m.render(window, cx,
//!         |this: &mut Self, entry, w, cx| this.choose(entry, w, cx),
//!         |this, w, cx| this.close_menu(w, cx),
//!         |this| this.menu.as_mut())
//! }))
//! // Closing: `if let Some(m) = self.menu.take() { m.close(&self.focus, window, cx) }`.
//! ```

use crate::appearance::{hsla, tokens};
use crate::commands::{
    Dismiss, LIST, OpenItem, SelectFirst, SelectLast, SelectNext, SelectPageDown, SelectPageUp,
    SelectPrev,
};
use crate::kit::sheet::Return;
use gpui::{
    AccessibleAction, Anchor, AnyElement, App, Bounds, Context, FocusHandle, IntoElement, Pixels,
    Point, Role, SharedString, Window, anchored, deferred, div, point, prelude::*, px,
};

/// Where a menu opens.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum At {
    /// Under this control or row, its trailing edges aligned (above it when there is no room
    /// below).
    Below(Bounds<Pixels>),
    /// Above this control, its leading edges aligned (below it when there is no room above):
    /// for a control at the foot of a column, as the sidebar's account row.
    Above(Bounds<Pixels>),
    /// At the pointer (a right-click).
    Pointer(Point<Pixels>),
}

/// One item of a menu.
#[derive(Clone, Debug)]
pub struct Item<K> {
    pub id: K,
    /// The item's name in element ids and walkthroughs (`menu-{name}`).
    pub name: SharedString,
    pub label: SharedString,
    pub key: Option<SharedString>,
    pub hint: Option<SharedString>,
    pub destructive: bool,
    /// A separator before this item (the start of a group).
    pub group: bool,
    /// Shown switched off: dimmed, its hint says why, choosing it does nothing.
    pub disabled: bool,
}

impl<K> Item<K> {
    pub fn new(id: K, name: impl Into<SharedString>, label: impl Into<SharedString>) -> Self {
        Item {
            id,
            name: name.into(),
            label: label.into(),
            key: None,
            hint: None,
            destructive: false,
            group: false,
            disabled: false,
        }
    }

    /// The key that does the same with the row focused, shown at the item's end ("e").
    pub fn key(mut self, key: impl Into<SharedString>) -> Self {
        let k: SharedString = key.into();
        self.key = Some(k).filter(|k| !k.is_empty());
        self
    }

    /// Words that explain the item: its tooltip's words, spoken as its description.
    pub fn hint(mut self, hint: Option<impl Into<SharedString>>) -> Self {
        self.hint = hint.map(Into::into);
        self
    }

    /// Deletes, voids, ends or skips: the negative colour, after a separator.
    pub fn destructive(mut self) -> Self {
        self.destructive = true;
        self
    }

    /// Shown switched off, with its hint saying why (Delete on the active budget).
    pub fn disabled(mut self) -> Self {
        self.disabled = true;
        self
    }

    /// Starts a group: a separator before it.
    pub fn group(mut self) -> Self {
        self.group = true;
        self
    }
}

/// An open menu. See the module's doc comment.
pub struct Menu<K> {
    /// The menu's element id and walkthrough name.
    pub id: &'static str,
    /// Its accessible name ("More actions for Corner Hardware").
    pub label: SharedString,
    pub items: Vec<Item<K>>,
    pub selected: usize,
    pub focus: FocusHandle,
    pub at: At,
    back: Return,
}

impl<K: Clone + 'static> Menu<K> {
    /// Open with the focus in it, the first item highlighted; remembers where the focus was.
    pub fn open<T: 'static>(
        items: Vec<Item<K>>,
        at: At,
        window: &mut Window,
        cx: &mut Context<T>,
    ) -> Self {
        let mut back = Return::default();
        back.remember(window, cx);
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        // A button that opened the menu takes the focus back as its click ends; take it again
        // once that is done, so Esc and the arrows reach the menu whichever way it opened.
        let again = focus.clone();
        cx.defer_in(window, move |_, window, cx| window.focus(&again, cx));
        Menu {
            id: "menu",
            label: SharedString::default(),
            items,
            selected: 0,
            focus,
            at,
            back,
        }
    }

    /// The menu's id and accessible name.
    pub fn named(mut self, id: &'static str, label: impl Into<SharedString>) -> Self {
        self.id = id;
        self.label = label.into();
        self
    }

    /// Move the highlight by `by` items, wrapping at the ends.
    pub fn step(&mut self, by: isize) {
        let n = self.items.len() as isize;
        if n > 0 {
            self.selected = (self.selected as isize + by).rem_euclid(n) as usize;
        }
    }

    pub fn first(&mut self) {
        self.selected = 0;
    }

    pub fn last(&mut self) {
        self.selected = self.items.len().saturating_sub(1);
    }

    /// The highlighted item.
    pub fn highlighted(&self) -> Option<K> {
        self.items.get(self.selected).map(|i| i.id.clone())
    }

    /// The items' names, in order (what tests and the event log read).
    pub fn names(&self) -> Vec<String> {
        self.items.iter().map(|i| i.name.to_string()).collect()
    }

    /// Close: the focus goes back where it was when the menu opened, or to `fallback` (the
    /// row's list).
    pub fn close(mut self, fallback: &FocusHandle, window: &mut Window, cx: &mut App) {
        self.back.restore(fallback, window, cx);
    }

    /// Draw the menu. `on_choose` gets the chosen item (the page closes the menu first, then
    /// acts); `on_close` runs on Esc and a press outside it; `menu_of` finds the open menu in the
    /// page, so the list keys (j/k, the arrows, Home, End, Enter) move and choose here.
    pub fn render<T: 'static>(
        &self,
        window: &Window,
        cx: &mut Context<T>,
        on_choose: impl Fn(&mut T, K, &mut Window, &mut Context<T>) + Clone + 'static,
        on_close: impl Fn(&mut T, &mut Window, &mut Context<T>) + Clone + 'static,
        menu_of: impl Fn(&mut T) -> Option<&mut Menu<K>> + Clone + 'static,
    ) -> AnyElement {
        let t = tokens(cx);
        let down = {
            let m = menu_of.clone();
            cx.listener(move |this: &mut T, _: &SelectNext, _, cx| {
                if let Some(menu) = m(this) {
                    menu.step(1);
                    cx.notify();
                }
            })
        };
        let up = {
            let m = menu_of.clone();
            cx.listener(move |this: &mut T, _: &SelectPrev, _, cx| {
                if let Some(menu) = m(this) {
                    menu.step(-1);
                    cx.notify();
                }
            })
        };
        let to_first = {
            let m = menu_of.clone();
            move |this: &mut T, cx: &mut Context<T>| {
                if let Some(menu) = m(this) {
                    menu.first();
                    cx.notify();
                }
            }
        };
        let to_last = {
            let m = menu_of.clone();
            move |this: &mut T, cx: &mut Context<T>| {
                if let Some(menu) = m(this) {
                    menu.last();
                    cx.notify();
                }
            }
        };
        let choose_highlighted = {
            let m = menu_of.clone();
            let f = on_choose.clone();
            cx.listener(move |this: &mut T, _: &OpenItem, w, cx| {
                let on =
                    m(this).and_then(|menu| menu.items.get(menu.selected).map(|i| !i.disabled));
                if on != Some(true) {
                    return;
                }
                if let Some(k) = m(this).and_then(|menu| menu.highlighted()) {
                    f(this, k, w, cx);
                }
            })
        };
        let (f1, l1) = (to_first.clone(), to_last.clone());
        let close_key = on_close.clone();
        let close_out = on_close;
        // Never taller than the window: a longer menu scrolls.
        let tallest = (window.viewport_size().height - px(8.0)).max(px(80.0));
        let id = self.id;
        let mut list = div()
            .id(id)
            .debug_selector(move || id.to_string())
            .role(Role::Menu)
            .aria_label(self.label.clone())
            .track_focus(&self.focus)
            .key_context(LIST)
            .on_action(down)
            .on_action(up)
            .on_action(cx.listener(move |this, _: &SelectFirst, _, cx| f1(this, cx)))
            .on_action(cx.listener(move |this, _: &SelectPageUp, _, cx| to_first(this, cx)))
            .on_action(cx.listener(move |this, _: &SelectLast, _, cx| l1(this, cx)))
            .on_action(cx.listener(move |this, _: &SelectPageDown, _, cx| to_last(this, cx)))
            .on_action(choose_highlighted)
            .on_action(cx.listener(move |this, _: &Dismiss, w, cx| close_key(this, w, cx)))
            .on_mouse_down_out(cx.listener(move |this, _, w, cx| close_out(this, w, cx)))
            .occlude()
            .min_w(px(240.0))
            .max_w(px(360.0))
            .max_h(tallest)
            .p_1()
            .flex()
            .flex_col()
            .overflow_y_scroll()
            .rounded_md()
            .border_1()
            .border_color(hsla(t.border))
            .bg(hsla(t.raised))
            .shadow_md();
        for (i, item) in self.items.iter().enumerate() {
            let sel = i == self.selected;
            let prev_destructive = i > 0 && self.items[i - 1].destructive;
            if i > 0 && (item.group || (item.destructive && !prev_destructive)) {
                // A separator without margins: `anchored` measures its child without them.
                list = list.child(div().py_1().child(div().h(px(1.0)).bg(hsla(t.border))));
            }
            let name = item.name.clone();
            let k = item.id.clone();
            let k2 = item.id.clone();
            let (c1, c2) = (on_choose.clone(), on_choose.clone());
            let off = item.disabled;
            let this = cx.entity().downgrade();
            list = list.child(
                div()
                    .id(SharedString::from(format!("menu-{name}")))
                    .debug_selector(move || format!("menu-{name}"))
                    .role(Role::MenuItem)
                    .aria_label(item.label.clone())
                    .aria_selected(sel)
                    .when(sel, |d| d.aria_active_descendant())
                    .when_some(item.hint.clone(), |d, h| d.aria_description(h))
                    .when_some(item.key.clone(), |d, k| d.aria_keyshortcuts(k))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_4()
                    .px_2()
                    .py_1()
                    .rounded_sm()
                    .cursor_pointer()
                    .text_sm()
                    .text_color(hsla(if item.disabled {
                        t.text_secondary
                    } else if item.destructive {
                        t.negative
                    } else {
                        t.text
                    }))
                    .when(sel, |d| d.bg(hsla(t.selected_row)))
                    .hover(|d| d.bg(hsla(t.selected_row)))
                    .on_click(cx.listener(move |this, _, w, cx| {
                        if !off {
                            c1(this, k.clone(), w, cx)
                        }
                    }))
                    .on_a11y_action(AccessibleAction::Click, move |_, window, cx| {
                        if off {
                            return;
                        }
                        let k = k2.clone();
                        let c = c2.clone();
                        this.update(cx, |this, cx| c(this, k, window, cx)).ok();
                    })
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .child(item.label.clone())
                            // A switched-off item says why under its name.
                            .when_some(item.hint.clone().filter(|_| off), |d, h| {
                                d.child(
                                    div()
                                        .max_w(px(300.0))
                                        .text_xs()
                                        .whitespace_normal()
                                        .child(h),
                                )
                            }),
                    )
                    .when_some(item.key.clone(), |d, k| {
                        d.child(
                            div()
                                .flex_shrink_0()
                                .text_xs()
                                .text_color(hsla(t.text_secondary))
                                .child(k),
                        )
                    }),
            );
        }
        let placed = match self.at {
            At::Below(target) => anchored()
                .anchor(Anchor::TopRight)
                .attach(target, Anchor::BottomRight)
                .snap_to_window_with_margin(px(4.0)),
            // A little air between the menu and its control (the offset turns with the menu).
            At::Above(target) => anchored()
                .anchor(Anchor::BottomLeft)
                .attach(target, Anchor::TopLeft)
                .offset(point(px(0.0), px(-4.0)))
                .snap_to_window_with_margin(px(4.0)),
            At::Pointer(p) => anchored()
                .anchor(Anchor::TopLeft)
                .position(p)
                .snap_to_window_with_margin(px(4.0)),
        };
        deferred(placed.child(list))
            .with_priority(1)
            .into_any_element()
    }
}
