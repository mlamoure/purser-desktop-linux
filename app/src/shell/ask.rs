//! The Ask popover (server #1266): the picked items as chips (each removable), the Ask / Have
//! it change something switch, the message, the helper line, the not-connected warning, and
//! Send (`Ctrl+Enter`). It opens over the page from `a`, `c`, `p`, the agent bar's buttons or a
//! pick, and sends one request about every chip (up to 20).

use crate::agent::api::{self, Mode, View};
use crate::agent::store::AgentStore;
use crate::agent::words;
use crate::appearance::{hsla, tokens};
use crate::commands::{CommandId, Send};
use crate::report;
use crate::shell::agent_panel::Anchor;
use crate::shell::agent_view;
use crate::ui;
use crate::ui::PressExt as _;
use gpui::{
    App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement,
    Render, Role, SharedString, Window, div, prelude::*, px,
};
use gpui_component::input::{InputEvent, Textarea, TextareaState};

pub enum AskEvent {
    /// Cancel, Esc, or sent: the shell closes the popover.
    Close,
}

pub struct AskPopover {
    pub mode: Mode,
    pub items: Vec<Anchor>,
    view: Option<View>,
    input: Entity<TextareaState>,
    store: Entity<AgentStore>,
    sending: bool,
    error: Option<String>,
}

impl EventEmitter<AskEvent> for AskPopover {}

impl AskPopover {
    pub fn new(
        mode: Mode,
        items: Vec<Anchor>,
        text: Option<String>,
        view: Option<View>,
        store: Entity<AgentStore>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = cx.new(|cx| TextareaState::new(window, cx).auto_grow(3, 8));
        if let Some(t) = text {
            input.update(cx, |s, cx| s.set_value(t, window, cx));
        }
        cx.subscribe_in(&input, window, |this, _, ev: &InputEvent, window, cx| {
            if let InputEvent::PressEnter {
                secondary: true, ..
            } = ev
            {
                this.send(window, cx);
            }
        })
        .detach();
        cx.observe(&store, |_, _, cx| cx.notify()).detach();
        input.update(cx, |s, cx| s.focus(window, cx));
        let mut items = items;
        items.truncate(api::MAX_ANCHORS);
        AskPopover {
            mode,
            items,
            view,
            input,
            store,
            sending: false,
            error: None,
        }
    }

    /// Add rows while the popover is open (Shift-click, Shift+j/k), up to 20 in all.
    pub fn add(&mut self, anchors: Vec<Anchor>, cx: &mut Context<Self>) {
        for a in anchors {
            if self.items.len() < api::MAX_ANCHORS && !self.items.contains(&a) {
                self.items.push(a);
            }
        }
        cx.notify();
    }

    pub fn text(&self, cx: &App) -> String {
        self.input.read(cx).value().to_string()
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    fn can_send(&self, cx: &App) -> bool {
        let text = self.text(cx);
        !self.sending
            && !self.items.is_empty()
            && !text.trim().is_empty()
            && text.chars().count() <= api::MAX_TEXT
    }

    pub fn send(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_send(cx) {
            return;
        }
        self.sending = true;
        self.error = None;
        let text = self.text(cx).trim().to_string();
        let anchors = self.items.iter().map(|a| a.api.clone()).collect();
        let this = cx.entity().downgrade();
        let (mode, view) = (self.mode, self.view.clone());
        self.store.update(cx, |s, cx| {
            s.send(mode, text, anchors, view, cx, move |r, cx| {
                this.update(cx, |p, cx| {
                    p.sending = false;
                    match r {
                        Ok(_) => cx.emit(AskEvent::Close),
                        Err(e) => p.error = Some(e),
                    }
                    cx.notify();
                })
                .ok();
            })
        });
        cx.notify();
    }
}

impl Focusable for AskPopover {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.input.read(cx).focus_handle(cx)
    }
}

impl Render for AskPopover {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = tokens(cx);
        let store = self.store.read(cx);
        let name = store.agent_name();
        let connected = store.agent_state() == Some(api::AgentState::Connected);
        let title = words::popover_title(self.mode, &name);
        let helper = words::popover_helper(self.mode, &name);
        let can_send = self.can_send(cx);
        let this = cx.entity().downgrade();
        let change = self.mode == Mode::Change;
        let send_label = if self.sending {
            "Sending…".to_string()
        } else {
            words::send_label(self.mode, &name)
        };
        div()
            .id("ask-popover")
            .role(Role::Dialog)
            .aria_label(title.clone())
            .on_action(cx.listener(|this, _: &Send, window, cx| this.send(window, cx)))
            .w(px(460.0))
            .max_w_full()
            .flex()
            .flex_col()
            .gap_3()
            .p_4()
            .rounded_lg()
            .border_1()
            .border_color(hsla(t.agent))
            .bg(hsla(t.raised))
            .text_color(hsla(t.text))
            .child(
                ui::heading("ask-title", 2, title)
                    .text_color(hsla(t.agent))
                    .font_weight(gpui::FontWeight::SEMIBOLD),
            )
            .child(
                div()
                    .id("ask-items")
                    .role(Role::List)
                    .aria_label("Picked items")
                    .flex()
                    .flex_wrap()
                    .gap_1()
                    .children(self.items.iter().enumerate().map(|(ix, a)| {
                        let label = a.label.clone();
                        div()
                            .id(("ask-item", ix))
                            .role(Role::ListItem)
                            .flex()
                            .items_center()
                            .gap_1()
                            .max_w_full()
                            .child(agent_view::anchor_chip(&a.api, cx))
                            .child(
                                ui::button(SharedString::from(format!("ask-remove-{ix}")), "×")
                                    .accessibility_label(format!("Remove {label}"))
                                    .on_press(ui::pressed(cx, move |this, _, cx| {
                                        if ix < this.items.len() {
                                            this.items.remove(ix);
                                            report::event(
                                                cx,
                                                "agent_anchor_removed",
                                                serde_json::json!({"left": this.items.len()}),
                                            );
                                            cx.notify();
                                        }
                                    })),
                            )
                    })),
            )
            .child(agent_view::mode_switch(
                "ask-mode",
                self.mode,
                move |m, _, cx| {
                    this.update(cx, |p, cx| {
                        p.mode = m;
                        report::event(
                            cx,
                            "agent_mode",
                            serde_json::json!({"mode": format!("{m:?}").to_lowercase()}),
                        );
                        cx.notify();
                    })
                    .ok();
                },
            ))
            .child(Textarea::new(&self.input).aria_label("Your message"))
            .child(agent_view::note("ask-helper", helper, cx))
            .when(!connected, |d| {
                d.child(
                    div()
                        .id("ask-queued")
                        .role(Role::Status)
                        .aria_label(words::NOT_CONNECTED_WARNING)
                        .text_sm()
                        .text_color(hsla(t.warning))
                        .child(words::NOT_CONNECTED_WARNING),
                )
            })
            .when_some(self.error.clone(), |d, e| {
                d.child(agent_view::error_line("ask-error", e, cx))
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .pt_2()
                    .border_t_1()
                    .border_color(hsla(t.border))
                    .when(change, |d| {
                        d.child(
                            div()
                                .text_xs()
                                .text_color(hsla(t.text_secondary))
                                .child("Shift-click adds rows"),
                        )
                    })
                    .child(div().flex_1())
                    .child(ui::tagged(
                        "ask-cancel",
                        ui::button("ask-cancel", "Cancel")
                            .on_press(ui::pressed(cx, |_, _, cx| cx.emit(AskEvent::Close))),
                    ))
                    .child(
                        ui::tagged(
                            "ask-send",
                            ui::command_button("ask-send", &send_label, CommandId::Send).on_press(
                                ui::pressed(cx, |this, window, cx| this.send(window, cx)),
                            ),
                        )
                        // Dimmed until there is something to send; never disabled (see agent_bar).
                        .when(!can_send, |d| d.opacity(0.55)),
                    ),
            )
    }
}
