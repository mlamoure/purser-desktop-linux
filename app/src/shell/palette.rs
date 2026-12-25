//! The command palette (`Ctrl+K`, L7): one searchable list of everything a person can do or open,
//! with the shared command names (server #1334): the pages, each account, the agent tools, this
//! page's actions and the app's. Built on `gpui-component`'s accessible command list (a search
//! field over a list box); entries come from the command registry, so a new command appears here
//! by being registered with `palette: true`.
//!
//! Choosing an entry closes the palette, gives the focus back to where it was, and only then runs
//! the command, so a page command reaches the page and an agent command anchors on the item that
//! was focused before the palette opened.

use crate::commands::{self, COMMANDS, CommandId, Group};
use crate::nav::Route;
use crate::ui;
use gpui::{App, Context, Entity, EventEmitter, IntoElement, Render, Window, div, prelude::*};
use gpui_component::IndexPath;
use gpui_component::command::{Command, CommandGroup, CommandItem, CommandState};

/// What an entry does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PaletteEntry {
    Command(CommandId),
    Navigate(Route),
}

pub enum PaletteEvent {
    Run(PaletteEntry),
    Dismissed,
}

/// One row: its name, its keys as shown, and what it does.
#[derive(Clone, Debug)]
pub struct PaletteItem {
    pub name: String,
    pub keys: String,
    pub entry: PaletteEntry,
}

/// The entries of one opening, grouped as shown: (heading, rows).
#[derive(Clone, Debug, Default)]
pub struct Entries {
    pub groups: Vec<(String, Vec<PaletteItem>)>,
}

impl Entries {
    /// Build the list for the current page: `page_commands` are the page commands it offers,
    /// `add_label` the name `n` has there, `accounts` the session's accounts.
    pub fn build(
        agent: &str,
        page_commands: &[CommandId],
        add_label: Option<&str>,
        accounts: &[(String, String)],
    ) -> Entries {
        let mut groups = Vec::new();
        for group in Group::ALL {
            let mut items: Vec<PaletteItem> = COMMANDS
                .iter()
                .filter(|s| s.palette && s.group == group)
                .filter(|s| s.group != Group::Page || page_commands.contains(&s.id))
                .map(|s| {
                    let name = match (s.id, add_label) {
                        (CommandId::AddItem, Some(label)) => label.to_string(),
                        _ => s.title(agent),
                    };
                    PaletteItem {
                        name,
                        keys: commands::display_keys(s.keys),
                        entry: PaletteEntry::Command(s.id),
                    }
                })
                .collect();
            // The places to go first: the pages, Search and the accounts. Settings' sections, one
            // entry each but all one command (L82), come last: two dozen of them would push the
            // rest out of the opened list.
            if let Some(at) = items
                .iter()
                .position(|i| i.entry == PaletteEntry::Command(CommandId::GoToSettingsSection))
            {
                items.splice(
                    at..=at,
                    accounts.iter().map(|(id, name)| PaletteItem {
                        name: name.clone(),
                        keys: String::new(),
                        entry: PaletteEntry::Navigate(Route::Account {
                            id: id.clone(),
                            name: name.clone(),
                        }),
                    }),
                );
                items.extend(
                    crate::nav::SETTINGS_SECTIONS
                        .iter()
                        .map(|(key, name)| PaletteItem {
                            name: format!("Settings › {name}"),
                            keys: String::new(),
                            entry: PaletteEntry::Navigate(Route::Settings {
                                section: (*key).to_string(),
                            }),
                        }),
                );
            }
            if !items.is_empty() {
                groups.push((group.label().to_string(), items));
            }
        }
        Entries { groups }
    }

    pub fn get(&self, ix: IndexPath) -> Option<&PaletteEntry> {
        self.groups.get(ix.section)?.1.get(ix.row).map(|i| &i.entry)
    }

    /// Every entry's name, in order (tests).
    pub fn names(&self) -> Vec<&str> {
        self.groups
            .iter()
            .flat_map(|(_, items)| items.iter().map(|i| i.name.as_str()))
            .collect()
    }
}

pub struct Palette {
    state: Entity<CommandState>,
    entries: Entries,
}

impl EventEmitter<PaletteEvent> for Palette {}

impl Palette {
    pub fn new(entries: Entries, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let state = cx.new(|cx| CommandState::new(window, cx));
        state.update(cx, |s, cx| s.focus(window, cx));
        Palette { state, entries }
    }

    pub fn entries(&self) -> &Entries {
        &self.entries
    }
}

impl Render for Palette {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let this = cx.entity().downgrade();
        let this2 = this.clone();
        let mut command = Command::new(&self.state)
            .placeholder("Type a command, a page or an account")
            .aria_label("Command palette")
            .max_h(gpui::px(420.0))
            .on_confirm(move |ix, _, cx| {
                this.update(cx, |p, cx| {
                    if let Some(e) = p.entries.get(ix).cloned() {
                        cx.emit(PaletteEvent::Run(e));
                    }
                })
                .ok();
            })
            .on_cancel(move |_, cx| {
                this2
                    .update(cx, |_, cx| cx.emit(PaletteEvent::Dismissed))
                    .ok();
            });
        for (heading, items) in &self.entries.groups {
            let group = CommandGroup::new()
                .label(heading.clone())
                .items(items.iter().map(|item| {
                    let keys = item.keys.clone();
                    let name2 = item.name.clone();
                    CommandItem::new()
                        .label(item.name.clone())
                        .keywords([heading.clone()])
                        .child(move |_, cx: &mut App| {
                            div()
                                .flex()
                                .w_full()
                                .items_center()
                                .gap_2()
                                .child(div().flex_1().child(name2.clone()))
                                .when(!keys.is_empty(), |d| d.child(ui::key_cap(keys.clone(), cx)))
                        })
                }));
            command = command.group(group);
        }
        let t = crate::appearance::tokens(cx);
        // One box: a header with the Close button (the pointer path out), then the list.
        div()
            .w_full()
            .flex()
            .flex_col()
            .rounded_lg()
            .border_1()
            .border_color(crate::appearance::hsla(t.border))
            .bg(crate::appearance::hsla(t.raised))
            .overflow_hidden()
            .child(
                div()
                    .flex()
                    .items_center()
                    .px_3()
                    .pt_1()
                    .child(div().flex_1().child(ui::section_label("Commands", cx)))
                    .child(ui::tagged(
                        "palette-close",
                        ui::button("palette-close", "Close")
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(PaletteEvent::Dismissed))),
                    )),
            )
            .child(command.bordered(false))
    }
}
