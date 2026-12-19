//! The status line at the bottom (DESIGN.md §6): live state, the server and how its certificate
//! is trusted, bank feed sync, agent presence, and key hints for the current view, then the
//! "All keys" button. Each part is a status item with an accessible name.
//!
//! The live part reads [`crate::live::status_words`] (#5). Placeholders until their issues fill
//! them: bank feeds (#5/#9). The agent's presence comes from `agent_bar::presence_words`. Their
//! words are built here, from plain values, so the owners only pass state.

use crate::appearance::{hsla, tokens};
use crate::commands::{self, CommandId, ShowKeys};
use crate::model::{Connection, Session, Trust};
use crate::ui;
use gpui::{App, IntoElement, Role, SharedString, div, prelude::*};
use gpui_component::tooltip::Tooltip;

/// The server part: `purser.example.com, signed in as alex@example.com, pinned Purser CA`. It is
/// the one place the app names the server and the signed-in person (issue #34).
pub fn server_words(session: &Session) -> String {
    let Some(server) = session.server.clone() else {
        return match &session.connection {
            Connection::Synthetic => "Server: none, synthetic data".into(),
            _ => "Server: not connected yet".into(),
        };
    };
    let state = match &session.connection {
        Connection::NotConnected(why) => format!("not connected ({why})"),
        Connection::Ready => "not signed in".into(),
        Connection::Busy(step) => step.to_string(),
        Connection::SignedIn => match &session.user {
            Some(user) => format!("signed in as {user}"),
            None => "signed in".into(),
        },
        Connection::Failed(e) => format!("not connected: {e}"),
        Connection::IdentityChanged => "identity changed, re-pair this server".into(),
        Connection::Synthetic => return "Server: none, synthetic data".into(),
    };
    let trust = match session.trust {
        Some(Trust::PinnedCa) => ", pinned Purser CA",
        Some(Trust::System) => ", system trust",
        None => "",
    };
    let kept = if session.memory_only && session.connection == Connection::SignedIn {
        ", sign-in not saved (no keyring)"
    } else {
        ""
    };
    format!("Server: {server}, {state}{trust}{kept}")
}

/// The key hints: the page's own, then the app-wide ones (only when signed in: on the Connect
/// screen the agent and the palette do nothing).
pub fn hint_words(page_hints: &[CommandId], signed_in: bool, agent: &str) -> Vec<(String, String)> {
    let app_wide: &[CommandId] = if signed_in {
        &[CommandId::Ask, CommandId::OpenPalette]
    } else {
        &[]
    };
    page_hints
        .iter()
        .chain(app_wide.iter())
        .map(|id| {
            let s = commands::spec(*id);
            let keys = s
                .keys
                .iter()
                .take(1)
                .map(|k| commands::display_key(k))
                .collect::<String>();
            (keys, s.title(agent))
        })
        .collect()
}

pub fn render(
    session: &Session,
    page_hints: &[CommandId],
    signed_in: bool,
    agent: &str,
    presence: &str,
    notice: Option<&str>,
    cx: &App,
) -> impl IntoElement {
    let t = tokens(cx);
    let part = |id: &'static str, words: String| {
        let whole: SharedString = words.clone().into();
        div()
            .id(id)
            .role(Role::Status)
            .aria_label(words.clone())
            // A part cut short by a narrow window shows its whole words on hover.
            .tooltip(move |w, cx| Tooltip::new(whole.clone()).build(w, cx))
            // Narrow windows truncate the parts; the All keys button always stays.
            .min_w_0()
            .overflow_hidden()
            .whitespace_nowrap()
            .text_ellipsis()
            .child(words)
    };
    let hints = hint_words(page_hints, signed_in, agent);
    let hint_label = hints
        .iter()
        .map(|(k, n)| format!("{k} {n}"))
        .collect::<Vec<_>>()
        .join(", ");
    div()
        .id("status-line")
        .flex()
        .items_center()
        .gap_4()
        .px_3()
        .py_1()
        .text_xs()
        .bg(hsla(t.status_line))
        .text_color(hsla(t.text_secondary))
        .border_t_1()
        .border_color(hsla(t.border))
        .child(part("status-live", crate::live::status_words(cx)))
        .child(part("status-server", server_words(session)))
        .child(part("status-feeds", "Bank feeds: not loaded".into()))
        .child(part("status-agent", presence.to_string()))
        // A short message after a command (e.g. "Logs copied"); a status part, so it is announced.
        .when_some(notice, |d, words| {
            d.child(
                part("status-notice", words.to_string())
                    .debug_selector(|| "status-notice".into())
                    .flex_shrink_0()
                    .text_color(hsla(t.text)),
            )
        })
        .child(div().flex_1())
        .child(
            div()
                .id("status-hints")
                .role(Role::Status)
                .aria_label(format!("Keys: {hint_label}"))
                .flex()
                .flex_shrink(4.0)
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .gap_3()
                .children(hints.into_iter().map(|(k, n)| {
                    div()
                        .flex()
                        .flex_shrink_0()
                        .gap_1()
                        .child(ui::key_cap(k, cx))
                        .child(n)
                })),
        )
        .child(ui::tagged(
            "show-keys",
            ui::command_button("show-keys", "All keys", CommandId::ShowKeys)
                .on_click(|_, window, cx| window.dispatch_action(Box::new(ShowKeys), cx)),
        ))
}
