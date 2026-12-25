//! The investment pages' menus and the questions their destructive items ask (DESIGN.md §17.4
//! "Menus and selection"): a row's "⋯", the holding page's "⋯" and "Edit positions", the column
//! sets. One menu is open at a time; it opens under its button (or at the pointer for a
//! right-click), Esc closes it and gives the focus back.
use super::*;
use crate::kit::menu::{At, Item, Menu};
use gpui::{Bounds, Pixels};
use positions::{Action, Change};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

/// What a menu item does.
#[derive(Clone, Debug)]
pub(super) enum Entry {
    /// Open a holding's page.
    Open(Route),
    /// Show or hide a holding's lots under it in the table.
    ToggleLots(String),
    /// What if I sell… (the sale estimate's form).
    Estimate(String),
    Classify(String),
    Price(String),
    /// Ask the agent about the row.
    Ask,
    /// Copy the row as text.
    Copy,
    /// The holding page's sections.
    Events,
    Positions,
    ImportLots,
    Dates,
    Refresh,
    /// A position form (Set quantity, Record buy, Record split) or Close.
    Position(Change),
    AddPosition,
    /// A lot's details beside the table, and its plan name.
    LotDetails(String),
    Plan(String),
    /// Void a broker's closed lot (its id, and the lot in words).
    Void(String, String),
    /// Reverse a position event (its id, and the event in words).
    Reverse(String, String),
    /// A column set: use it, make one, delete the one in use.
    UseSet(String),
    NewSet,
    DeleteSet,
    /// The Investments page's scope: all accounts or one group.
    Scope(&'static str),
}

/// What a question asks before it acts (DESIGN.md §17.4 "Forms": it names what will happen, in
/// the web's words, and starts on Cancel).
pub(super) struct Confirm {
    pub words: String,
    pub action: &'static str,
    pub then: Entry,
    /// Drawn in the negative colour: it deletes, voids or closes (Reopen does not).
    pub destructive: bool,
}

/// Where each menu button and row was last drawn, so a menu opened from the keyboard opens
/// under it.
#[derive(Clone, Default)]
pub(super) struct Places(pub Rc<RefCell<HashMap<String, Bounds<Pixels>>>>);

impl Places {
    pub fn get(&self, key: &str) -> Option<Bounds<Pixels>> {
        self.0.borrow().get(key).copied()
    }

    /// `el` with its bounds recorded under `key` as it is drawn.
    pub fn track(&self, key: impl Into<String>, el: impl IntoElement) -> gpui::Div {
        let key = key.into();
        let map = self.0.clone();
        gpui::div().relative().child(el).child(
            gpui::canvas(
                move |bounds, _, _| {
                    map.borrow_mut().insert(key.clone(), bounds);
                },
                |_, _, _, _| {},
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full(),
        )
    }
}

/// The question an item asks first, if it is one that cannot be undone.
pub(super) fn question(entry: &Entry) -> Option<Confirm> {
    let (words, action) = match entry {
        Entry::Position(change) if change.action == Action::Close => (
            format!(
                "Close {}? It holds no shares; it leaves the positions and stays as read-only history.",
                change.symbol
            ),
            "Close position",
        ),
        // As the account's Reopen asks (L90).
        Entry::Position(change) if change.action == Action::Reopen => (
            format!(
                "Reopen {}? It will accept events again; Purser checks it does not overlap another position.",
                change.symbol
            ),
            "Reopen",
        ),
        // The web's `VOID_CLOSED_CONFIRM`.
        Entry::Void(_, lot) => (
            format!("Void the closed lot {lot}? It stays in the history and counts for nothing."),
            "Void",
        ),
        Entry::Reverse(_, event) => (
            format!(
                "Reverse {event}? Purser keeps the original and records a reversal, with its cash movements."
            ),
            "Reverse",
        ),
        Entry::DeleteSet => (
            "Delete this column set? The built-in sets stay.".to_string(),
            "Delete",
        ),
        _ => return None,
    };
    Some(Confirm {
        words,
        action,
        destructive: !matches!(entry, Entry::Position(c) if c.action == Action::Reopen),
        then: entry.clone(),
    })
}

impl InvestmentsPage {
    /// Open a menu of `items`, named for assistive technology.
    pub(super) fn open_menu(
        &mut self,
        items: Vec<Item<Entry>>,
        at: At,
        id: &'static str,
        label: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if items.is_empty() {
            return;
        }
        self.menu = Some(Menu::open(items, at, window, cx).named(id, label));
        cx.notify();
    }

    /// Where a menu opens from the keyboard: under the control recorded as `key`, else at the
    /// pointer.
    pub(super) fn below(&self, key: &str, window: &Window) -> At {
        self.places
            .get(key)
            .map_or_else(|| At::Pointer(window.mouse_position()), At::Below)
    }

    pub(super) fn close_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(menu) = self.menu.take() {
            let fallback = self.focus_for_tables(window, cx);
            menu.close(&fallback, window, cx);
        }
        cx.notify();
    }

    /// The table the focus belongs to, else the page.
    fn focus_for_tables(&self, window: &Window, cx: &App) -> FocusHandle {
        [&self.table_focus, &self.lots_focus, &self.vest_focus]
            .into_iter()
            .find(|f| f.contains_focused(window, cx))
            .cloned()
            .unwrap_or_else(|| self.focus.clone())
    }

    /// A menu item was chosen (the menu is closed first).
    pub(super) fn choose(&mut self, entry: Entry, window: &mut Window, cx: &mut Context<Self>) {
        self.close_menu(window, cx);
        if let Some(q) = question(&entry) {
            self.confirm = Some(q);
            window.focus(&self.confirm_focus, cx);
            cx.notify();
            return;
        }
        self.act(entry, window, cx);
    }

    /// The question was answered: act on yes, keep things as they were on no.
    pub(super) fn answered(&mut self, yes: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(q) = self.confirm.take() else {
            return;
        };
        window.focus(&self.focus, cx);
        if yes {
            self.act(q.then, window, cx);
        }
        cx.notify();
    }

    fn act(&mut self, entry: Entry, window: &mut Window, cx: &mut Context<Self>) {
        match entry {
            Entry::Open(route) => shell::navigate(route, window, cx),
            Entry::ToggleLots(key) => self.toggle_row(&key, cx),
            Entry::Estimate(id) => self.edit(Form::Estimate(id), window, cx),
            Entry::Classify(s) => self.edit(Form::Classify(s), window, cx),
            Entry::Price(s) => self.edit(Form::Price(s), window, cx),
            Entry::Ask => {
                if let Some(anchor) = self.focused_anchor(window, cx) {
                    agent_panel::ask(agent_panel::AskKind::Ask, vec![anchor], window, cx);
                }
            }
            Entry::Copy => {
                if let Some(text) = self.focused_text(window, cx) {
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
                }
            }
            Entry::Events => {
                self.holding.events = !self.holding.events;
                if self.holding.events {
                    self.watch_events(cx);
                }
            }
            Entry::Positions => self.holding.positions = !self.holding.positions,
            Entry::ImportLots => self.edit(Form::Import, window, cx),
            Entry::Dates => self.edit(Form::Range, window, cx),
            Entry::Refresh => {
                self.reset();
                self.load(cx)
            }
            Entry::Position(change) if matches!(change.action, Action::Close | Action::Reopen) => {
                match change.request(&Default::default()) {
                    Ok((method, path, body)) => self.send(method, path, body, cx),
                    Err(e) => self.error = Some(e),
                }
            }
            Entry::Position(change) => self.edit(Form::Position(change), window, cx),
            Entry::AddPosition => {
                let new = Change::new(
                    Action::Create,
                    &json!({"id": account(&self.route), "symbol": symbol(&self.route)}),
                );
                self.edit(Form::Position(new), window, cx)
            }
            Entry::LotDetails(id) => self.open_lot(id, window, cx),
            Entry::Plan(path) => self.edit(Form::Plan(path), window, cx),
            Entry::Void(id, _) => self.send(
                Method::POST,
                format!("/lot-dispositions/{}/void", segment(&id)),
                json!({}),
                cx,
            ),
            Entry::Reverse(id, _) => self.send(
                Method::POST,
                format!("/position-events/{}/reverse", segment(&id)),
                json!({}),
                cx,
            ),
            Entry::UseSet(name) => {
                self.active_columns = name;
                self.reads.row_lots.clear();
                self.table.open.clear();
                // A set with period columns reads the portfolio with its period.
                self.change(cx);
            }
            Entry::NewSet => self.edit(Form::Columns, window, cx),
            Entry::DeleteSet => {
                self.column_sets.remove(&self.active_columns);
                self.active_columns = "Simple".into();
                self.error = self.persist_columns(cx).err();
                self.remember(cx);
            }
            Entry::Scope(group) => {
                self.view.group = group.into();
                self.change(cx)
            }
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_cannot_be_undone_asks_first_in_words() {
        let q = question(&Entry::Void("d1".into(), "of Jun 15, 2025".into())).unwrap();
        assert_eq!(q.action, "Void");
        assert!(q.words.starts_with("Void the closed lot of Jun 15, 2025?"));
        assert!(question(&Entry::Refresh).is_none());
        assert!(question(&Entry::DeleteSet).is_some());
    }
}
