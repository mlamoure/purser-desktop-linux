//! The agent group's popovers and the in-window cards (server #1266):
//!
//! - the **queue** popover from the "N queued" chip (a count, never a list; Clear queue);
//! - the **connect steps** (before any agent was heard from, and from the queue popover);
//! - the **disconnected card** (last contact, queue expiry, the socket address and connection
//!   actions together), on hover or focus of the agent button, or on activating it;
//! - the **working strip** above the page while a change request is being worked on;
//! - the **Request done** cards, in the window (no desktop notifications in the beta, L11).

use crate::agent::api::AgentState;
use crate::agent::store::{AgentStore, Completion};
use crate::agent::{time, words};
use crate::appearance::{hsla, tokens};
use crate::kit::notice::{self, Notice};
use crate::report;
use crate::shell::{agent_panel, agent_view};
use crate::ui;
use crate::ui::PressExt as _;
use gpui::{
    App, ClipboardItem, Context, Div, Entity, EventEmitter, FocusHandle, Focusable, IntoElement,
    Render, Role, SharedString, Window, div, prelude::*, px,
};
use gpui_component::Disableable as _;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PopoverKind {
    Queue,
    Connect,
    Disconnected,
}

impl PopoverKind {
    pub fn title(self) -> &'static str {
        match self {
            PopoverKind::Queue => "Queue",
            PopoverKind::Connect => "Connect your AI agent",
            PopoverKind::Disconnected => "Agent not connected",
        }
    }
}

pub enum CardEvent {
    Close,
    Switch(PopoverKind),
}

pub struct AgentPopover {
    pub kind: PopoverKind,
    store: Entity<AgentStore>,
    focus: FocusHandle,
    confirm: bool,
    busy: bool,
    error: Option<String>,
    skill_tab: bool,
    copied: bool,
    /// Whether the person is an administrator (`None` until `/auth/me` answers): the token
    /// link and Not now are theirs.
    admin: Option<bool>,
    /// Not now's question is open: hide the agent tools for everyone?
    hiding: bool,
}

impl EventEmitter<CardEvent> for AgentPopover {}

impl AgentPopover {
    pub fn new(
        kind: PopoverKind,
        store: Entity<AgentStore>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&store, |_, _, cx| cx.notify()).detach();
        let focus = cx.focus_handle().tab_stop(true);
        window.focus(&focus, cx);
        if kind == PopoverKind::Connect {
            let this = cx.entity().downgrade();
            store.update(cx, |s, cx| {
                s.read_admin(cx, move |admin, cx| {
                    this.update(cx, |p, cx| {
                        p.admin = admin;
                        cx.notify();
                    })
                    .ok();
                })
            });
        }
        AgentPopover {
            kind,
            store,
            focus,
            confirm: false,
            busy: false,
            error: None,
            skill_tab: false,
            copied: false,
            admin: None,
            hiding: false,
        }
    }

    /// Not now → Hide agent tools: the agent tools go for everyone; Settings brings them back.
    fn hide_tools(&mut self, cx: &mut Context<Self>) {
        self.busy = true;
        self.error = None;
        let this = cx.entity().downgrade();
        self.store.update(cx, |s, cx| {
            s.hide_tools(cx, move |r, cx| {
                this.update(cx, |p, cx| {
                    p.busy = false;
                    match r {
                        Ok(()) => cx.emit(CardEvent::Close),
                        Err(e) => p.error = Some(e),
                    }
                    cx.notify();
                })
                .ok();
            })
        });
        cx.notify();
    }

    fn clear(&mut self, cx: &mut Context<Self>) {
        self.busy = true;
        self.error = None;
        let this = cx.entity().downgrade();
        self.store.update(cx, |s, cx| {
            s.clear_queue(cx, move |r, cx| {
                this.update(cx, |p, cx| {
                    p.busy = false;
                    match r {
                        Ok(_) => cx.emit(CardEvent::Close),
                        Err(e) => p.error = Some(e),
                    }
                    cx.notify();
                })
                .ok();
            })
        });
        cx.notify();
    }

    fn copy(&mut self, text: String, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.copied = true;
        report::event(cx, "agent_instructions_copied", serde_json::json!({}));
        cx.notify();
    }

    fn connect_steps(&mut self, cx: &mut Context<Self>) -> Div {
        let t = tokens(cx);
        let store = self.store.read(cx);
        let connected = store.agent_state() == Some(AgentState::Connected);
        let public_url = store
            .config
            .as_ref()
            .map(|c| c.public_url.clone())
            .unwrap_or_default();
        let (_, instructions) = words::connect_instructions(&public_url);
        let step = |n: &str| {
            div()
                .flex_shrink_0()
                .w(px(20.0))
                .h(px(20.0))
                .rounded_full()
                .flex()
                .items_center()
                .justify_center()
                .text_xs()
                .text_color(hsla(t.agent))
                .border_1()
                .border_color(hsla(t.agent))
                .child(n.to_string())
        };
        let skill = self.skill_tab;
        let copied = self.copied;
        let instr = instructions.clone();
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(agent_view::note(
                "connect-intro",
                "Connect the agent you already use to answer your questions and requests here.",
                cx,
            ))
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(step("1"))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(ui::heading("connect-step-1", 3, "Give your agent access").font_weight(gpui::FontWeight::SEMIBOLD))
                            .child(agent_view::note(
                                "connect-token",
                                "A token decides what it can read and change.",
                                cx,
                            ))
                            // An administrator goes to API tokens; anyone else asks one (the web).
                            .child(if self.admin == Some(false) {
                                agent_view::note("connect-ask-admin", ASK_ADMIN_FOR_TOKEN, cx).into_any_element()
                            } else {
                                div()
                                    .flex()
                                    .child(ui::tagged(
                                        "connect-create-token",
                                        crate::kit::controls::link("connect-create-token", "Create a token…").on_press(
                                            ui::pressed(cx, |_, w, cx| {
                                                cx.emit(CardEvent::Close);
                                                crate::shell::navigate(
                                                    crate::nav::Route::Settings { section: "agents".into() },
                                                    w,
                                                    cx,
                                                );
                                            }),
                                        ),
                                    ))
                                    .into_any_element()
                            }),
                    ),
            )
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(step("2"))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .child(ui::heading("connect-step-2", 3, "Tell your agent how to connect to the Purser UI").font_weight(gpui::FontWeight::SEMIBOLD))
                            // Instructions or Skill: the kit's segmented control.
                            .child(div().flex().child(crate::kit::controls::segmented(
                                "connect-tabs",
                                &[(false, "Instructions"), (true, "Skill")],
                                skill,
                                crate::kit::controls::chosen(cx, |this: &mut Self, v, _, cx| {
                                    this.skill_tab = v;
                                    cx.notify();
                                }),
                            )))
                            .when(!skill, |d| {
                                d.child(
                                    div()
                                        .id("connect-instructions")
                                        .role(Role::Paragraph)
                                        .aria_label(instructions.clone())
                                        .p_2()
                                        .rounded_md()
                                        .bg(hsla(t.surface))
                                        .text_sm()
                                        .child(instructions.clone()),
                                )
                                .child(ui::tagged(
                                    "connect-copy",
                                    ui::button("connect-copy", if copied { "Copied" } else { "Copy instructions" })
                                        .on_press(ui::pressed(cx, move |this, _, cx| this.copy(instr.clone(), cx))),
                                ))
                            })
                            .when(skill, |d| {
                                d.child(agent_view::note(
                                    "connect-skill",
                                    "Agents that read skills over MCP get the purser-ui skill from Purser automatically. Others can install it from Purser’s documentation.",
                                    cx,
                                ))
                            }),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(step("3"))
                    .child(
                        div()
                            .id("connect-status")
                            .role(Role::Status)
                            .aria_label(if connected { "Connected" } else { "Waiting for your agent…" })
                            .flex_1()
                            .px_2()
                            .py_1()
                            .rounded_md()
                            .bg(hsla(t.surface))
                            .text_sm()
                            .text_color(hsla(if connected { t.positive } else { t.text_secondary }))
                            .child(if connected { "Connected" } else { "Waiting for your agent…" }),
                    ),
            )
    }

    fn queue(&mut self, cx: &mut Context<Self>) -> Div {
        let store = self.store.read(cx);
        let n = store.queued();
        let (heading, note) = words::queue_popover(n, &store.agent_name(), store.expire_days());
        let items = words::count(n, "item");
        let confirm = self.confirm;
        let busy = self.busy;
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(ui::heading("queue-heading", 3, heading).font_weight(gpui::FontWeight::SEMIBOLD))
            .child(agent_view::note("queue-note", note, cx))
            .when(confirm, |d| {
                d.child(agent_view::note(
                    "queue-confirm",
                    format!("Clear {items}? They are not sent to your agent."),
                    cx,
                ))
            })
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap_2()
                    .when(!confirm, |d| {
                        d.child(ui::tagged(
                            "queue-connect",
                            ui::button("queue-connect", "Show the connect steps").on_press(
                                ui::pressed(cx, |_, _, cx| {
                                    cx.emit(CardEvent::Switch(PopoverKind::Connect))
                                }),
                            ),
                        ))
                        .child(ui::tagged(
                            "queue-clear",
                            ui::button("queue-clear", "Clear queue").on_press(ui::pressed(
                                cx,
                                |this, _, cx| {
                                    this.confirm = true;
                                    cx.notify();
                                },
                            )),
                        ))
                    })
                    .when(confirm, |d| {
                        d.child(ui::tagged(
                            "queue-cancel",
                            ui::button("queue-cancel", "Cancel").on_press(ui::pressed(
                                cx,
                                |this, _, cx| {
                                    this.confirm = false;
                                    cx.notify();
                                },
                            )),
                        ))
                        .child(ui::tagged(
                            "queue-clear-confirm",
                            ui::button(
                                "queue-clear-confirm",
                                if busy {
                                    "Clearing…".to_string()
                                } else {
                                    format!("Clear {items}")
                                },
                            )
                            .on_press(ui::pressed(cx, |this, _, cx| this.clear(cx))),
                        ))
                    }),
            )
    }
}

/// The disconnected card's content, shared by the hover card and the popover.
pub fn disconnected_body(store: &AgentStore, cx: &App) -> Div {
    let t = tokens(cx);
    let Some(s) = &store.summary else {
        return div();
    };
    let (heading, body) = words::disconnected_card(&s.agent, store.expire_days(), time::now());
    let public_url = store
        .config
        .as_ref()
        .map(|c| c.public_url.clone())
        .unwrap_or_default();
    let (socket, _) = words::connect_instructions(&public_url);
    div()
        .flex()
        .flex_col()
        .gap_2()
        .child(
            ui::heading("disconnected-heading", 3, heading).font_weight(gpui::FontWeight::SEMIBOLD),
        )
        .child(agent_view::note("disconnected-presence", body, cx))
        .child(
            div()
                .pt_2()
                .border_t_1()
                .border_color(hsla(t.border))
                .text_sm()
                .child(format!("Socket address {socket}")),
        )
}

impl Focusable for AgentPopover {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for AgentPopover {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = tokens(cx);
        let kind = self.kind;
        let body = match kind {
            PopoverKind::Queue => self.queue(cx),
            PopoverKind::Connect => self.connect_steps(cx),
            PopoverKind::Disconnected => disconnected_body(self.store.read(cx), cx).child(
                div()
                    .flex()
                    .gap_2()
                    .child(ui::tagged(
                        "disconnected-connect",
                        ui::button("disconnected-connect", "Show the connect steps").on_press(
                            ui::pressed(cx, |_, _, cx| {
                                cx.emit(CardEvent::Switch(PopoverKind::Connect))
                            }),
                        ),
                    ))
                    .child(ui::tagged(
                        "disconnected-panel",
                        ui::button("disconnected-panel", "Open the panel").on_press(ui::pressed(
                            cx,
                            |_, window, cx| {
                                cx.emit(CardEvent::Close);
                                agent_panel::show_thread(None, false, window, cx);
                            },
                        )),
                    )),
            ),
        };
        div()
            .id("agent-popover")
            .role(Role::Dialog)
            .aria_label(kind.title())
            .track_focus(&self.focus)
            .w(px(440.0))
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
            .when(kind == PopoverKind::Connect, |d| {
                d.child(
                    ui::heading("agent-popover-title", 2, kind.title())
                        .font_weight(gpui::FontWeight::SEMIBOLD),
                )
            })
            .child(body)
            .when_some(self.error.clone(), |d, e| {
                d.child(if notice::offers_sign_in(&e) {
                    Notice::error("agent-popover-error", e).into_any_element()
                } else {
                    agent_view::error_line("agent-popover-error", e, cx).into_any_element()
                })
            })
            .child(self.footer(kind, cx))
    }
}

impl AgentPopover {
    /// The buttons at the foot: Close; on the connect steps an administrator's Not now instead,
    /// which asks first and then hides the agent tools for everyone (the web's).
    fn footer(&mut self, kind: PopoverKind, cx: &mut Context<Self>) -> Div {
        let t = tokens(cx);
        let not_now = kind == PopoverKind::Connect
            && self.admin == Some(true)
            && self.store.read(cx).enabled();
        let close = || {
            ui::tagged(
                "agent-popover-close",
                crate::kit::controls::button(
                    "agent-popover-close",
                    "Close",
                    crate::kit::controls::Kind::Standard,
                )
                .on_press(ui::pressed(cx, |_, _, cx| cx.emit(CardEvent::Close))),
            )
        };
        let mut foot = div()
            .flex()
            .flex_wrap()
            .justify_end()
            .items_center()
            .gap_2()
            .pt_3()
            .border_t_1()
            .border_color(hsla(t.border));
        if !not_now {
            return foot.child(close());
        }
        if !self.hiding {
            return foot.child(ui::tagged(
                "connect-not-now",
                crate::kit::controls::button(
                    "connect-not-now",
                    "Not now",
                    crate::kit::controls::Kind::Standard,
                )
                .on_press(ui::pressed(cx, |this, _, cx| {
                    this.hiding = true;
                    cx.notify();
                })),
            ));
        }
        let busy = self.busy;
        let cancel = ui::tagged(
            "connect-hide-cancel",
            crate::kit::controls::button(
                "connect-hide-cancel",
                "Cancel",
                crate::kit::controls::Kind::Standard,
            )
            .disabled(busy)
            .on_press(ui::pressed(cx, |this, _, cx| {
                this.hiding = false;
                cx.notify();
            })),
        )
        .into_any_element();
        let hide = ui::tagged(
            "connect-hide",
            crate::kit::controls::button(
                "connect-hide",
                "Hide agent tools",
                crate::kit::controls::Kind::Destructive,
            )
            .disabled(busy)
            .on_press(ui::pressed(cx, |this, _, cx| this.hide_tools(cx))),
        )
        .into_any_element();
        foot = foot.child(
            div()
                .id("connect-hide-question")
                .role(Role::Status)
                .aria_label(HIDE_QUESTION)
                .w_full()
                .text_xs()
                .text_color(hsla(t.text_secondary))
                .child(HIDE_QUESTION),
        );
        foot.child(crate::kit::dialog::buttons(Some(hide), cancel))
    }
}

/// Not now's question (the web's words).
const HIDE_QUESTION: &str =
    "Hide the agent tools for everyone? You can turn them back on in Settings.";

/// The connect steps' words for a person who cannot create a token (the web's).
const ASK_ADMIN_FOR_TOKEN: &str = "Ask a Purser admin to create a token for your agent.";

/// The working strip above the page: one line per claimed change request.
pub fn working_strip(store: &Entity<AgentStore>, cx: &App) -> Option<Div> {
    let working = store.read(cx).working();
    if working.is_empty() {
        return None;
    }
    let t = tokens(cx);
    Some(
        div()
            .flex()
            .flex_col()
            .children(working.into_iter().enumerate().map(|(ix, w)| {
                let (line, changed) = words::working(&w.first_line, w.changed);
                let spoken = match &changed {
                    Some(c) => crate::kit::values::sentences([&line, c]),
                    None => line.clone(),
                };
                let id = w.request_id.clone();
                div()
                    .id(SharedString::from(format!("working-{ix}")))
                    .role(Role::Status)
                    .aria_label(spoken)
                    .flex()
                    .items_center()
                    .gap_4()
                    .mx_4()
                    .mt_2()
                    .px_3()
                    .py_1()
                    .rounded_md()
                    .border_1()
                    .border_color(hsla(t.agent))
                    .text_sm()
                    .text_color(hsla(t.agent))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .child(line),
                    )
                    .children(changed)
                    .child(ui::tagged(
                        "working-show",
                        ui::button(
                            SharedString::from(format!("working-show-{ix}")),
                            "Show in panel",
                        )
                        .on_press(move |window, cx| {
                            agent_panel::show_thread(Some(id.clone()), false, window, cx)
                        }),
                    ))
            })),
    )
}

/// The Request done cards, bottom right of the page area.
pub fn done_cards(store: &Entity<AgentStore>, cx: &App) -> Option<Div> {
    let done: Vec<Completion> = store.read(cx).completions();
    if done.is_empty() {
        return None;
    }
    let t = tokens(cx);
    let name = store.read(cx).agent_name();
    let cards = done.into_iter().enumerate().map(|(ix, c)| {
        let heading = words::request_done(c.count);
        let (rid, rid2, rid3) = (
            c.request_id.clone(),
            c.request_id.clone(),
            c.request_id.clone(),
        );
        let aid = c.answer.id.clone();
        let store = store.clone();
        div()
            .id(SharedString::from(format!("done-{ix}")))
            .role(Role::Region)
            .aria_label("Request done")
            .w(px(340.0))
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .rounded_lg()
            .border_1()
            .border_color(hsla(t.border))
            .bg(hsla(t.raised))
            .text_color(hsla(t.text))
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap_2()
                    .child(
                        ui::heading(SharedString::from(format!("done-heading-{ix}")), 2, heading)
                            .flex_1()
                            .font_weight(gpui::FontWeight::SEMIBOLD),
                    )
                    .child(ui::tagged(
                        "done-dismiss",
                        ui::button(SharedString::from(format!("done-dismiss-{ix}")), "×")
                            .accessibility_label("Dismiss request result")
                            .on_press(move |_, cx| store.update(cx, |s, cx| s.dismiss(&aid, cx))),
                    )),
            )
            .when(
                c.answer.outcome == Some(crate::agent::api::Outcome::CouldNot),
                |d| {
                    d.child(agent_view::note(
                        SharedString::from(format!("done-could-not-{ix}")),
                        format!("{name} could not finish this."),
                        cx,
                    ))
                },
            )
            .when_some(c.answer.text.clone(), |d, text| {
                d.child(agent_view::answer_text(
                    format!("done-text-{ix}"),
                    &text,
                    cx,
                ))
            })
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_1()
                    .child(ui::tagged(
                        "done-what-changed",
                        ui::button(
                            SharedString::from(format!("done-changes-{ix}")),
                            "Show what changed",
                        )
                        .on_press(move |window, cx| {
                            agent_panel::show_thread(Some(rid.clone()), false, window, cx);
                            show_changes(window, cx);
                        }),
                    ))
                    .child(ui::tagged(
                        "done-open",
                        ui::button(
                            SharedString::from(format!("done-open-{ix}")),
                            "Open in panel",
                        )
                        .on_press(move |window, cx| {
                            agent_panel::show_thread(Some(rid2.clone()), false, window, cx)
                        }),
                    ))
                    .child(ui::tagged(
                        "done-follow-up",
                        ui::button(
                            SharedString::from(format!("done-follow-{ix}")),
                            "Ask a follow-up",
                        )
                        .on_press(move |window, cx| {
                            agent_panel::show_thread(Some(rid3.clone()), true, window, cx)
                        }),
                    )),
            )
    });
    Some(div().flex().flex_col().gap_2().children(cards))
}

fn show_changes(_window: &mut Window, cx: &mut App) {
    crate::shell::with_panel(cx, |p, cx| p.show_changes(cx));
}
