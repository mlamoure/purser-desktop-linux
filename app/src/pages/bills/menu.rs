//! A row's own actions in one "⋯" menu at the row's end (purser#1498, L59), the register's row
//! menu (L47) on Bills & income: a schedule's Show or Hide occurrences, Edit…, Pause or Resume and
//! End…; an occurrence's Enter, Override…, Statement… (a card payment), Reset (an override),
//! Update evidence… and Skip. Enter on a row or the ⋯ button opens it; j/k or the
//! arrows move, Enter chooses, Esc or a press outside closes it, and the focus goes back to the
//! row. Destructive items (End…, Skip) sit after a separator in the destructive style; End keeps
//! its confirmation. A hint that sat on a button is the item's tooltip and accessible
//! description. The model is the register's (`pages/account`: `open_menu`, `close_menu`,
//! `choose`, `menu_move`, `menu_popover`), drawn under the ⋯ button rather than at a row height
//! of a virtual list.

use super::widgets::tag;
use super::{BillsPage, Item};
use crate::appearance::{hsla, tokens};
use crate::commands::{
    self, CommandId, Dismiss, OpenItem, SelectFirst, SelectLast, SelectNext, SelectPageDown,
    SelectPageUp, SelectPrev,
};
use crate::report;
use crate::ui;
use crate::ui::PressExt as _;
use gpui::{
    Anchor, AnyElement, Context, FocusHandle, IntoElement, Role, SharedString, Window, anchored,
    deferred, div, prelude::*, px,
};

/// One item of a row's menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Entry {
    Occurrences,
    Edit,
    Pause,
    Resume,
    End,
    Enter,
    Override,
    Statement,
    Reset,
    Evidence,
    Skip,
}

impl Entry {
    /// The item's name in selectors, events and tests.
    pub fn key(self) -> &'static str {
        match self {
            Entry::Occurrences => "occurrences",
            Entry::Edit => "edit",
            Entry::Pause => "pause",
            Entry::Resume => "resume",
            Entry::End => "end",
            Entry::Enter => "enter",
            Entry::Override => "override",
            Entry::Statement => "statement",
            Entry::Reset => "reset",
            Entry::Evidence => "evidence",
            Entry::Skip => "skip",
        }
    }

    fn destructive(self) -> bool {
        matches!(self, Entry::End | Entry::Skip)
    }

    /// The words that sat on the button as its tooltip (decision 210).
    fn hint(self) -> Option<&'static str> {
        match self {
            Entry::Statement => Some("Record the card statement balance this payment pays"),
            Entry::Reset => {
                Some("Undo your override — the rule's date, name and estimate come back")
            }
            Entry::Skip => Some("Skip this occurrence — it will not come back"),
            _ => None,
        }
    }

    /// The page key that does the same with the row focused (L35).
    fn command(self) -> Option<CommandId> {
        match self {
            Entry::Occurrences => Some(CommandId::ShowOccurrences),
            Entry::Edit => Some(CommandId::EditItem),
            _ => None,
        }
    }
}

pub(super) struct Menu {
    pub item: Item,
    pub entries: Vec<Entry>,
    pub selected: usize,
    pub focus: FocusHandle,
}

impl BillsPage {
    /// What a list item's menu offers, in order; empty for an occurrence that is no longer
    /// expected (it has no actions).
    pub(super) fn menu_entries(&self, item: &Item) -> Vec<Entry> {
        let mut out = Vec::new();
        match item {
            Item::Schedule { key } => {
                let Some((_, r)) = self.row(key) else {
                    return out;
                };
                let status = r.schedule.status.as_str();
                out.push(Entry::Occurrences);
                if status != "ended" {
                    out.push(Entry::Edit);
                }
                match status {
                    "active" => out.push(Entry::Pause),
                    "paused" => out.push(Entry::Resume),
                    _ => {}
                }
                if status != "ended" {
                    out.push(Entry::End);
                }
            }
            Item::Occurrence { tx } => {
                let Some(p) = &self.panel else { return out };
                let Some(i) = p.instances().iter().find(|i| &i.transaction_id == tx) else {
                    return out;
                };
                if i.status != "expected" {
                    return out;
                }
                out.extend([Entry::Enter, Entry::Override]);
                if p.card_payment() {
                    out.push(Entry::Statement);
                }
                if i.pinned {
                    out.push(Entry::Reset);
                }
                // What the estimate is based on is information, not an action: it stays a
                // disclosure on the row (the certainty badge), as on the web.
                out.push(Entry::Evidence);
                out.push(Entry::Skip);
            }
        }
        out
    }

    /// The item's words as the menu shows them now (a toggle says what it will do).
    fn entry_label(&self, item: &Item, e: Entry) -> &'static str {
        let tx = match item {
            Item::Occurrence { tx } => Some(tx.as_str()),
            Item::Schedule { .. } => None,
        };
        match e {
            Entry::Occurrences => {
                let open = matches!(item, Item::Schedule { key }
                    if self.panel.as_ref().is_some_and(|p| &p.key == key));
                if open {
                    "Hide occurrences"
                } else {
                    "Show occurrences"
                }
            }
            Entry::Edit => "Edit…",
            Entry::Pause => "Pause",
            Entry::Resume => "Resume",
            Entry::End => "End…",
            Entry::Enter => "Enter",
            Entry::Override => "Override…",
            Entry::Statement => "Statement…",
            Entry::Reset => "Reset",
            Entry::Evidence => {
                if tx.is_some_and(|tx| self.evidence_open(tx)) {
                    "Hide evidence"
                } else {
                    "Update evidence…"
                }
            }
            Entry::Skip => "Skip",
        }
    }

    /// The ⋯ button: a press opens the menu of that list item.
    pub(super) fn open_menu_on(
        &mut self,
        item: &Item,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(ix) = self.items.iter().position(|i| i == item) {
            self.open_menu(ix, window, cx);
        }
    }

    /// The data under an open menu changed (a read arrived): its entries follow, the selection
    /// staying on the same entry where it still is. An item with nothing left keeps its menu
    /// until it closes (choosing checks again).
    pub(super) fn refresh_menu(&mut self) {
        let Some(item) = self.menu.as_ref().map(|m| m.item.clone()) else {
            return;
        };
        let entries = self.menu_entries(&item);
        let Some(m) = &mut self.menu else { return };
        if entries.is_empty() || entries == m.entries {
            return;
        }
        let current = m.entries.get(m.selected).copied();
        m.selected = current
            .and_then(|c| entries.iter().position(|e| *e == c))
            .unwrap_or(0);
        m.entries = entries;
    }

    /// Open the menu of the list item at `ix`, focused on its first entry.
    pub(super) fn open_menu(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = self.items.get(ix).cloned() else {
            return;
        };
        let entries = self.menu_entries(&item);
        if entries.is_empty() {
            return;
        }
        self.select(ix, cx);
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        report::event(
            cx,
            "bills_menu",
            serde_json::json!({"open": true, "item": item_id(&item),
                "entries": entries.iter().map(|e| e.key()).collect::<Vec<_>>()}),
        );
        self.menu = Some(Menu {
            item,
            entries,
            selected: 0,
            focus,
        });
        cx.notify();
    }

    /// Close the menu; the focus goes back to the row.
    pub(super) fn close_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.menu.take().is_some() {
            window.focus(&self.focus, cx);
            report::event(cx, "bills_menu", serde_json::json!({"open": false}));
            cx.notify();
        }
    }

    pub(super) fn menu_move(&mut self, by: isize, cx: &mut Context<Self>) {
        if let Some(m) = &mut self.menu {
            let n = m.entries.len() as isize;
            m.selected = ((m.selected as isize + by).rem_euclid(n)) as usize;
            cx.notify();
        }
    }

    fn menu_to(&mut self, last: bool, cx: &mut Context<Self>) {
        if let Some(m) = &mut self.menu {
            m.selected = if last { m.entries.len() - 1 } else { 0 };
            cx.notify();
        }
    }

    /// Run a menu item. The menu closes first (the focus back on the row); a form the item
    /// opens then takes the focus.
    pub(super) fn choose(&mut self, entry: Entry, window: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = self.menu.as_ref().map(|m| m.item.clone()) else {
            return;
        };
        self.close_menu(window, cx);
        if !self.menu_entries(&item).contains(&entry) {
            return; // the row changed under the menu (a live update)
        }
        report::event(
            cx,
            "bills_menu_choice",
            serde_json::json!({"entry": entry.key(), "item": item_id(&item)}),
        );
        match item {
            Item::Schedule { key } => {
                let Some(id) = self.row(&key).map(|(_, r)| r.schedule.id.clone()) else {
                    return;
                };
                match entry {
                    Entry::Occurrences => self.toggle_occurrences(&key, window, cx),
                    Entry::Edit => self.edit(&key, window, cx),
                    Entry::Pause => self.act(id, "pause", cx),
                    Entry::Resume => self.act(id, "resume", cx),
                    Entry::End => self.ask_end(&key, window, cx),
                    _ => {}
                }
            }
            Item::Occurrence { tx } => match entry {
                Entry::Enter => self.occ_action(tx, "enter", cx),
                Entry::Override => self.start_override(tx, window, cx),
                Entry::Statement => self.start_statement(tx, window, cx),
                Entry::Reset => self.occ_action(tx, "reset", cx),
                Entry::Skip => self.occ_action(tx, "skip", cx),
                Entry::Evidence => self.toggle_evidence(tx, window, cx),
                _ => {}
            },
        }
    }

    /// The menu's entries as their keys and the selected one (tests).
    pub fn menu(&self) -> Option<(Vec<&'static str>, usize)> {
        self.menu
            .as_ref()
            .map(|m| (m.entries.iter().map(|e| e.key()).collect(), m.selected))
    }

    /// The page's list holds the keyboard focus itself, not a menu or a field in it (tests).
    pub fn list_focused(&self, window: &Window) -> bool {
        self.focus.is_focused(window)
    }

    /// A row's ⋯ button, named "More actions for <name>", with its menu under it while open.
    pub(super) fn more_button(&self, item: Item, name: &str, cx: &mut Context<Self>) -> AnyElement {
        let id = item_id(&item).to_string();
        let open = self.menu.as_ref().is_some_and(|m| m.item == item);
        let it = item.clone();
        div()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .items_end()
            .child(tag(
                format!("bills-more-{id}"),
                ui::button(format!("bills-more-{id}"), "⋯")
                    .accessibility_label(format!("More actions for {name}"))
                    .on_press(ui::pressed(cx, move |this, w, cx| {
                        this.open_menu_on(&it, w, cx)
                    })),
            ))
            .when(open, |d| {
                // The menu's top right corner at the button's bottom right corner.
                d.child(
                    div()
                        .w(px(0.0))
                        .h(px(0.0))
                        .children(self.menu_popover(name, cx)),
                )
            })
            .into_any_element()
    }

    fn menu_popover(&self, name: &str, cx: &mut Context<Self>) -> Option<AnyElement> {
        let Menu {
            item,
            entries,
            selected,
            focus,
        } = self.menu.as_ref()?;
        let t = tokens(cx);
        let mut list = div()
            .id("bills-menu")
            .debug_selector(|| "bills-menu".to_string())
            .role(Role::Menu)
            .aria_label(format!("More actions for {name}"))
            .track_focus(focus)
            .key_context(commands::LIST)
            .on_action(cx.listener(|this, _: &SelectNext, _, cx| this.menu_move(1, cx)))
            .on_action(cx.listener(|this, _: &SelectPrev, _, cx| this.menu_move(-1, cx)))
            // The menu lies inside the page's list: its other moves stay in the menu.
            .on_action(cx.listener(|this, _: &SelectFirst, _, cx| this.menu_to(false, cx)))
            .on_action(cx.listener(|this, _: &SelectPageUp, _, cx| this.menu_to(false, cx)))
            .on_action(cx.listener(|this, _: &SelectLast, _, cx| this.menu_to(true, cx)))
            .on_action(cx.listener(|this, _: &SelectPageDown, _, cx| this.menu_to(true, cx)))
            .on_action(cx.listener(|this, _: &OpenItem, w, cx| {
                if let Some(e) = this.menu.as_ref().map(|m| m.entries[m.selected]) {
                    this.choose(e, w, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &Dismiss, w, cx| this.close_menu(w, cx)))
            .on_mouse_down_out(cx.listener(|this, _, w, cx| this.close_menu(w, cx)))
            .occlude()
            .w(px(220.0))
            .p_1()
            .flex()
            .flex_col()
            .rounded_md()
            .border_1()
            .border_color(hsla(t.border))
            .bg(hsla(t.raised))
            .shadow_md();
        for (i, entry) in entries.iter().copied().enumerate() {
            let label = self.entry_label(item, entry);
            let destructive = entry.destructive();
            let sel = i == *selected;
            if destructive && i > 0 && !entries[i - 1].destructive() {
                list = list.child(div().h(px(1.0)).my_1().bg(hsla(t.border)));
            }
            let keys = entry.command().map(|c| commands::spec(c).keys);
            let key = entry.key();
            list = list.child(
                div()
                    .id(SharedString::from(format!("bills-menu-{key}")))
                    .debug_selector(move || format!("bills-menu-{key}"))
                    .role(Role::MenuItem)
                    .aria_label(label)
                    .aria_selected(sel)
                    .when(sel, |d| d.aria_active_descendant())
                    .when_some(keys, |d, k| d.aria_keyshortcuts(commands::aria_keys(k)))
                    .when_some(entry.hint(), |d, h| {
                        d.aria_description(h).tooltip(move |w, cx| {
                            gpui_component::tooltip::Tooltip::new(h).build(w, cx)
                        })
                    })
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .px_2()
                    .py_1()
                    .rounded_sm()
                    .cursor_pointer()
                    .text_sm()
                    .text_color(hsla(if destructive { t.negative } else { t.text }))
                    .when(sel, |d| d.bg(hsla(t.selected_row)))
                    .on_press(ui::pressed(cx, move |this, w, cx| {
                        this.choose(entry, w, cx)
                    }))
                    .child(label)
                    .when_some(keys, |d, k| {
                        d.child(ui::key_cap(commands::display_keys(k), cx))
                    }),
            );
        }
        Some(
            deferred(
                anchored()
                    .anchor(Anchor::TopRight)
                    .snap_to_window()
                    .child(list),
            )
            .with_priority(1)
            .into_any_element(),
        )
    }
}

/// A list item's own id: the row's `account:schedule` key, or the occurrence's transaction.
fn item_id(item: &Item) -> &str {
    match item {
        Item::Schedule { key } => key,
        Item::Occurrence { tx } => tx,
    }
}
