//! The agent bar above the page: the agent group (server #1266) and the panel button.
//!
//! The group holds the agent button (its name and status word: connected, working, new
//! answers, not connected; "Connect your AI agent" before any agent was ever heard from), the
//! queue chip ("N queued", a count, never a list), and the tools: Ask {name}, Have {name}
//! change…, Ask about this page. Before any agent was heard from the tools are dimmed and
//! open the connect steps; afterwards they always work, and what is asked while the agent
//! is away waits in the queue. In pick mode the bar shows the banner that says what to do next.

use crate::agent::api::AgentState;
use crate::agent::store::AgentStore;
use crate::agent::words;
use crate::appearance::{hsla, tokens};
use crate::commands::{Ask, AskAboutPage, CommandId, HaveChange, ToggleAgentPanel};
use crate::shell::agent_cards::PopoverKind;
use crate::shell::agent_panel::{self, AskKind};
use crate::ui;
use gpui::{App, Entity, IntoElement, Pixels, Role, Window, div, prelude::*, rems};

/// The agent's presence as the status line says it.
pub fn presence_words(store: &AgentStore) -> String {
    if !store.has_backend() {
        return "Agent: not signed in".into();
    }
    words::presence(store.summary.as_ref())
}

/// How much the bar says, by the room it has (issue #32): everything, then shorter tool labels,
/// then without the status word beside the name (the badge still counts new answers). The
/// accessible names and tooltips keep the whole words at every width.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Fit {
    Full,
    Short,
    Shortest,
}

/// The tool labels at a fit: Ask, Have it change, Ask about this page.
pub fn tool_labels(fit: Fit, name: &str) -> [String; 3] {
    match fit {
        Fit::Full => [
            format!("Ask {name}"),
            format!("Have {name} change…"),
            "Ask about this page".into(),
        ],
        Fit::Short | Fit::Shortest => ["Ask".into(), "Change…".into(), "About this page".into()],
    }
}

/// The widest fit whose labels all fit in `room` on one row, measured in the UI font.
fn fit_for(
    room: Pixels,
    name: &str,
    status: Option<&str>,
    queue: Option<&str>,
    toggle: &str,
    window: &Window,
    cx: &App,
) -> Fit {
    use crate::kit::table::text_width;
    let rem = window.rem_size();
    let w = |text: &str| text_width(text, rems(0.875), rems(0.0), window, cx).to_pixels(rem);
    // The bar's padding and gaps, the presence dot, the badge and the group's border.
    let fixed = rems(6.0).to_pixels(rem);
    let needed = |fit: Fit| {
        let mut total = fixed + w(name) + w(toggle);
        if fit != Fit::Shortest
            && let Some(s) = status
        {
            total += w(s);
        }
        if let Some(q) = queue {
            total += w(q);
        }
        for l in tool_labels(fit, name) {
            total += w(&l);
        }
        total
    };
    [Fit::Full, Fit::Short]
        .into_iter()
        .find(|f| needed(*f) <= room)
        .unwrap_or(Fit::Shortest)
}

pub fn render(
    store: &Entity<AgentStore>,
    panel_open: bool,
    room: Pixels,
    window: &Window,
    cx: &App,
) -> impl IntoElement {
    let t = tokens(cx);
    let picking = agent_panel::picking(cx);
    let s = store.read(cx);
    let name = s.agent_name();
    let summary = s.summary.clone();
    let state = summary.as_ref().map(|s| s.agent.state);
    let never = state == Some(AgentState::Never) || !s.has_backend();
    let label = match &summary {
        Some(sm) => words::agent_label(sm),
        None if s.has_backend() => format!("{name}: loading"),
        None => format!("{name}: sign in to ask"),
    };
    let shown = if state == Some(AgentState::Never) {
        "Connect your AI agent".to_string()
    } else {
        name.clone()
    };
    let status = summary
        .as_ref()
        .filter(|sm| sm.agent.state != AgentState::Never)
        .map(words::status_word);
    let badge = summary.as_ref().map_or(0, |s| s.answered_unseen);
    let queued = s.queued();
    let hint = never.then_some(words::QUICK_CONNECT);
    let toggle = if panel_open {
        "Hide panel"
    } else {
        "Show panel"
    };
    let queue_words = (queued > 0).then(|| words::queue_chip(queued));
    let fit = fit_for(
        room,
        &shown,
        status.as_deref(),
        queue_words.as_deref(),
        toggle,
        window,
        cx,
    );
    let status = status.filter(|_| fit != Fit::Shortest);
    let [ask_label, change_label, page_label] = tool_labels(fit, &name);
    let [ask_name, change_name, page_name] = tool_labels(Fit::Full, &name);
    let dot = match state {
        Some(AgentState::Connected) => t.positive,
        Some(AgentState::Disconnected) => t.text_secondary,
        _ => t.border,
    };

    let tool = |id: &'static str,
                text: String,
                full: String,
                cmd: CommandId,
                action: Box<dyn gpui::Action>| {
        let keys = crate::commands::display_keys(crate::commands::spec(cmd).keys);
        let mut b = ui::quiet_command_button(id, &text, cmd)
            // A shorter label still says the whole command to a screen reader and on hover.
            .accessibility_label(format!("{full}, {keys}"))
            .on_click(move |_, window, cx| window.dispatch_action(action.boxed_clone(), cx));
        b = match hint {
            Some(h) => b.tooltip(h),
            None if text != full => b.tooltip(format!("{full} ({keys})")),
            None => b,
        };
        // Dimmed, not disabled: a disabled control is created without its click action in the
        // accessibility tree and never gains it later (AT-SPI fixes an object's interfaces), and the
        // web app uses aria-disabled for the same tools. The click opens the connect steps.
        ui::tagged(id, b).when(never, |d| d.opacity(0.55))
    };

    div()
        .id("agent-bar")
        .flex_wrap()
        .flex_shrink_0()
        .role(Role::Toolbar)
        .aria_label(format!("{name} tools"))
        .flex()
        .items_center()
        .gap_2()
        .px_4()
        .py_1()
        .border_b_1()
        .border_color(hsla(t.border))
        .child(
            div()
                .id("agent-group")
                .role(Role::Group)
                .aria_label(format!("Your AI agent, {name}"))
                .flex()
                // A narrow window wraps the tools onto a second line instead of pushing the
                // panel button out of the bar.
                .flex_wrap()
                .min_w_0()
                .items_center()
                .gap_1()
                .px_1()
                .rounded_md()
                .border_1()
                .border_color(hsla(t.agent))
                .child(
                    div()
                        .id("agent-presence")
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .gap_1()
                        .on_hover(move |hovered, window, cx| {
                            crate::shell::set_agent_hover(*hovered, window, cx)
                        })
                        .child(div().w_2().h_2().rounded_full().bg(hsla(dot)))
                        .child(ui::tagged(
                            "agent-button",
                            ui::quiet_button("agent-button", shown)
                                .accessibility_label(label.clone())
                                .when_some(hint, |b, h| b.tooltip(h))
                                .on_click(|_, window, cx| activate_agent(window, cx)),
                        ))
                        .when_some(status, |d, st| {
                            d.child(
                                div()
                                    .px_1()
                                    .rounded_sm()
                                    .text_xs()
                                    .text_color(hsla(t.agent))
                                    .child(st),
                            )
                        })
                        .when(badge > 0, |d| {
                            d.child(
                                div()
                                    .px_1()
                                    .rounded_full()
                                    .bg(hsla(t.agent))
                                    .text_xs()
                                    .text_color(hsla(t.on_accent))
                                    .child(badge.to_string()),
                            )
                        }),
                )
                .when(queued > 0, |d| {
                    d.child(ui::tagged(
                        "agent-queue",
                        ui::quiet_button("agent-queue", words::queue_chip(queued))
                            .accessibility_label(format!(
                                "{}, waiting for {name}",
                                words::queue_chip(queued)
                            ))
                            .on_click(|_, window, cx| {
                                crate::shell::open_agent_popover(PopoverKind::Queue, window, cx)
                            }),
                    ))
                })
                .child(tool(
                    "agent-ask",
                    ask_label,
                    ask_name,
                    CommandId::Ask,
                    Box::new(Ask),
                ))
                .child(tool(
                    "agent-change",
                    change_label,
                    change_name,
                    CommandId::HaveChange,
                    Box::new(HaveChange),
                ))
                .child(tool(
                    "agent-page",
                    page_label,
                    page_name,
                    CommandId::AskAboutPage,
                    Box::new(AskAboutPage),
                )),
        )
        .when_some(picking, |d, kind| {
            let what = match kind {
                AskKind::Change => "Pick what to change",
                _ => "Pick what to ask about",
            };
            let words = format!("{what}: focus it and press Enter, or click it. Esc cancels.");
            d.child(
                div()
                    .id("pick-banner")
                    .role(Role::Alert)
                    .aria_label(words.clone())
                    .px_2()
                    .rounded_md()
                    .bg(hsla(t.selected_row))
                    .text_sm()
                    .child(words),
            )
        })
        .child(div().flex_1())
        .child(ui::tagged(
            "agent-panel-toggle",
            ui::command_button("agent-panel-toggle", toggle, CommandId::ToggleAgentPanel)
                .on_click(|_, window, cx| window.dispatch_action(Box::new(ToggleAgentPanel), cx)),
        ))
}

/// The agent button: never heard from → the connect steps; away → the disconnected card;
/// connected → the panel's threads.
fn activate_agent(window: &mut Window, cx: &mut App) {
    let state = crate::agent::store::global(cx).and_then(|s| s.read(cx).agent_state());
    match state {
        Some(AgentState::Never) | None => {
            crate::shell::open_agent_popover(PopoverKind::Connect, window, cx)
        }
        Some(AgentState::Disconnected) => {
            crate::shell::open_agent_popover(PopoverKind::Disconnected, window, cx)
        }
        Some(AgentState::Connected) => agent_panel::show_thread(None, false, window, cx),
    }
}
