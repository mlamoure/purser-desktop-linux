//! The `?` key list: every command in the registry with its keys and its pointer path, grouped
//! as the palette groups them. A list like any other (j/k, Home/End); Esc or Close dismisses it.

use crate::appearance::{hsla, tokens};
use crate::commands::{
    self, COMMANDS, Group, LIST, SelectFirst, SelectLast, SelectNext, SelectPageDown, SelectPageUp,
    SelectPrev,
};
use crate::ui;
use gpui::{
    App, Context, EventEmitter, FocusHandle, Focusable, IntoElement, Render, Role, ScrollHandle,
    Window, div, prelude::*, px,
};

pub enum KeysHelpEvent {
    Dismissed,
}

/// One line of the list.
#[derive(Clone, Debug)]
pub struct KeyLine {
    pub group: Group,
    pub keys: String,
    pub what: String,
    pub pointer: &'static str,
}

/// Every line, in group order (tests read this too).
pub fn lines(agent: &str) -> Vec<KeyLine> {
    Group::ALL
        .iter()
        .flat_map(|g| {
            COMMANDS
                .iter()
                .filter(move |s| s.group == *g)
                .map(move |s| KeyLine {
                    group: *g,
                    keys: if s.keys.is_empty() {
                        format!(
                            "{}, then “{}”",
                            commands::display_keys(
                                commands::spec(commands::CommandId::OpenPalette).keys
                            ),
                            s.title(agent)
                        )
                    } else {
                        commands::display_keys(s.keys)
                    },
                    what: s.help.replace("{agent}", agent),
                    pointer: s.pointer,
                })
        })
        .collect()
}

pub struct KeysHelp {
    focus: FocusHandle,
    lines: Vec<KeyLine>,
    selected: usize,
    scroll: ScrollHandle,
}

impl EventEmitter<KeysHelpEvent> for KeysHelp {}

impl KeysHelp {
    pub fn new(agent: &str, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle().tab_stop(true);
        window.focus(&focus, cx);
        KeysHelp {
            focus,
            lines: lines(agent),
            selected: 0,
            scroll: ScrollHandle::new(),
        }
    }

    fn select(&mut self, ix: usize, cx: &mut Context<Self>) {
        self.selected = ix.min(self.lines.len().saturating_sub(1));
        // The list's children include one heading per group before its lines.
        let mut groups: Vec<Group> = self.lines[..=self.selected]
            .iter()
            .map(|l| l.group)
            .collect();
        groups.dedup();
        self.scroll.scroll_to_item(self.selected + groups.len());
        cx.notify();
    }
}

impl Focusable for KeysHelp {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for KeysHelp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = tokens(cx);
        let n = self.lines.len();
        // The widest keys in the UI font: a monospace one needs more than the 200 px.
        let keys_width = self
            .lines
            .iter()
            .map(|l| {
                let (size, floor) = (gpui::rems(0.75), gpui::rems(12.5));
                crate::kit::table::text_width(&l.keys, size, floor, window, cx).0
            })
            .fold(12.5, f32::max);
        let mut last_group = None;
        let mut rows = Vec::new();
        for (ix, l) in self.lines.iter().enumerate() {
            if last_group != Some(l.group) {
                rows.push(
                    div()
                        .pt_2()
                        .pb_1()
                        .child(ui::section_label(l.group.label(), cx))
                        .into_any_element(),
                );
                last_group = Some(l.group);
            }
            let selected = ix == self.selected;
            rows.push(
                div()
                    .id(("key-line", ix))
                    .role(Role::ListBoxOption)
                    .aria_label(format!("{}: {}. Pointer: {}", l.keys, l.what, l.pointer))
                    .aria_position_in_set(ix + 1)
                    .aria_size_of_set(n)
                    .aria_selected(selected)
                    .when(selected, |d| d.aria_active_descendant())
                    .flex()
                    .gap_3()
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .when(selected, |d| d.bg(hsla(t.selected_row)))
                    .on_click(cx.listener(move |this, _, _, cx| this.select(ix, cx)))
                    .child(
                        div()
                            .w(gpui::rems(keys_width))
                            .flex_shrink_0()
                            .flex()
                            .items_start()
                            .child(ui::key_cap(l.keys.clone(), cx)),
                    )
                    .child(div().flex_1().min_w_0().child(l.what.clone()))
                    .child(
                        div()
                            .w(px(220.0))
                            .flex_shrink_0()
                            .text_sm()
                            .text_color(hsla(t.text_secondary))
                            .child(l.pointer),
                    )
                    .into_any_element(),
            );
        }
        div()
            .id("keys-help")
            .role(Role::Dialog)
            .aria_label("All keys")
            .track_focus(&self.focus)
            .tab_stop(true)
            .key_context(LIST)
            .on_action(
                cx.listener(|this, _: &SelectNext, _, cx| this.select(this.selected + 1, cx)),
            )
            .on_action(cx.listener(|this, _: &SelectPrev, _, cx| {
                this.select(this.selected.saturating_sub(1), cx)
            }))
            .on_action(
                cx.listener(|this, _: &SelectPageDown, _, cx| this.select(this.selected + 10, cx)),
            )
            .on_action(cx.listener(|this, _: &SelectPageUp, _, cx| {
                this.select(this.selected.saturating_sub(10), cx)
            }))
            .on_action(cx.listener(|this, _: &SelectFirst, _, cx| this.select(0, cx)))
            .on_action(cx.listener(|this, _: &SelectLast, _, cx| this.select(usize::MAX, cx)))
            .w(px(820.0))
            .max_h(px(560.0))
            .flex()
            .flex_col()
            .gap_2()
            .p_4()
            .rounded_lg()
            .border_1()
            .border_color(hsla(t.border))
            .bg(hsla(t.raised))
            .text_color(hsla(t.text))
            .child(
                div()
                    .flex()
                    .items_center()
                    .child(
                        ui::heading("keys-heading", 2, "All keys")
                            .text_lg()
                            .font_weight(gpui::FontWeight::BOLD)
                            .flex_1(),
                    )
                    .child(ui::tagged(
                        "keys-close",
                        ui::button("keys-close", "Close")
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(KeysHelpEvent::Dismissed))),
                    )),
            )
            .child(
                div()
                    .id("key-lines")
                    .role(Role::ListBox)
                    .aria_label(format!("All keys, {n} commands"))
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .children(rows),
            )
    }
}
