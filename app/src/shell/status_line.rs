//! The status line at the bottom (DESIGN.md §6, §17.4 "Feedback", L81): only what is true and
//! fits its width — a register's selected rows and their total (L126), the live state, the server and how its certificate is trusted, the bank
//! feeds, the agent's presence, and the keys for the focused view — then the "All keys" button.
//!
//! Each part that has a page is a button to it: the server to Settings › Signed-in devices, the
//! bank feeds to Settings › Connections, the agent to its panel. A part with nothing true to say
//! is left out (the bank feeds before they are read, or when the server refused the read). The
//! parts are measured in the UI font: a part that would not fit whole is left out, last first,
//! so nothing is cut off; the whole words stay in each part's accessible name and tooltip.
//!
//! The signed-in person is named at the sidebar's foot, on the account row (L81 amends L45, L131).

use crate::accounts::ApiConnection;
use crate::appearance::{hsla, tokens};
use crate::commands::{self, CommandId, ShowKeys, ToggleAgentPanel};
use crate::model::{Connection, Session, Trust};
use crate::nav::Route;
use crate::pages::selection_total::SelectionTotal;
use crate::ui::{self, PressExt as _};
use gpui::{App, IntoElement, Role, SharedString, Window, div, prelude::*, px, rems};
use gpui_component::tooltip::Tooltip;

/// The server part's accessible name and tooltip: `Server: purser.example.com, signed in,
/// pinned Purser CA`; before signing in, the Connect screen's state.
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
        Connection::SignedIn => "signed in".into(),
        Connection::Failed(e) => format!("not connected: {}", e.trim_end_matches('.')),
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

/// The server part as drawn: short, since the tooltip has the whole of [`server_words`].
/// Signed in: `purser.example.com · pinned certificate`.
pub fn server_short(session: &Session) -> String {
    match (&session.server, &session.connection) {
        (Some(server), Connection::SignedIn) => {
            let trust = match session.trust {
                Some(Trust::PinnedCa) => " · pinned certificate",
                Some(Trust::System) => " · system trust",
                None => "",
            };
            let kept = if session.memory_only {
                " · sign-in not saved"
            } else {
                ""
            };
            format!("{server}{trust}{kept}")
        }
        _ => server_words(session),
    }
}

/// The bank feeds part: how many feeds are active, as the Settings home counts them; `None`
/// when the feeds are not known (not read yet, or the read was refused).
pub fn feeds_words(feeds: Option<&[ApiConnection]>) -> Option<String> {
    let feeds = feeds?;
    if feeds.is_empty() {
        return Some("No bank feeds".into());
    }
    let active = feeds.iter().filter(|f| f.status == "active").count();
    Some(format!("Bank feeds: {active} of {} active", feeds.len()))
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

/// Which parts fit `room`: they are taken in order while their widths (and `gap` between them)
/// fit; a part that does not fit is left out and the later, smaller ones may still fit. A
/// width of 0 (a text system that measures nothing) always fits.
pub fn fitting(widths: &[f32], room: f32, gap: f32) -> Vec<bool> {
    let mut used = 0.0;
    widths
        .iter()
        .map(|w| {
            let need = if used > 0.0 { w + gap } else { *w };
            if used + need <= room {
                used += need;
                true
            } else {
                false
            }
        })
        .collect()
}

/// What the status line shows, from the shell.
pub struct Line<'a> {
    /// The page's selected rows: how many, and their total.
    pub selection: Option<gpui::Entity<SelectionTotal>>,
    pub session: &'a Session,
    pub feeds: Option<&'a [ApiConnection]>,
    pub hints: &'a [CommandId],
    pub signed_in: bool,
    pub agent: &'a str,
    pub presence: &'a str,
}

/// The width of `text` in the UI font at `size` (the status line's `text_xs` is 0.75rem; its
/// buttons draw their labels at 0.875rem).
fn measure(text: &str, size: f32, window: &Window, cx: &App) -> f32 {
    use gpui_component::ActiveTheme as _;
    let font = gpui::font(cx.theme().font_family.clone());
    let size = rems(size).to_pixels(window.rem_size());
    let run = gpui::TextRun {
        len: text.len(),
        font,
        color: gpui::Hsla::default(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    f32::from(
        window
            .text_system()
            .shape_line(SharedString::from(text.to_string()), size, &[run], None)
            .width,
    )
}

/// A button's room around its label (8px each side and its border), a key hint's (its cap's
/// padding and border and the gap to its name).
const BUTTON_PAD: f32 = 20.0;
const HINT_PAD: f32 = 16.0;
const GAP: f32 = 16.0;
const TEXT: f32 = 0.75;
const BUTTON_TEXT: f32 = 0.875;

pub fn render(line: Line<'_>, window: &Window, cx: &App) -> impl IntoElement {
    let t = tokens(cx);
    let live = crate::live::status_words(cx);
    let server = server_short(line.session);
    let feeds = feeds_words(line.feeds);
    let hints = hint_words(line.hints, line.signed_in, line.agent);

    // The parts in the order they are kept: what is selected, live, server, feeds, agent, then
    // each key hint, each with the size and padding it is drawn with.
    let server_button = line.signed_in && line.session.connection == Connection::SignedIn;
    let mut texts: Vec<(String, f32, f32)> = Vec::new();
    texts.extend(line.selection.as_ref().map(|s| {
        let s = s.read(cx);
        let words = format!("{} {}", s.words(), s.button().unwrap_or_default());
        (words, BUTTON_TEXT, 2.0 * BUTTON_PAD)
    }));
    texts.extend([
        (live.clone(), TEXT, 0.0),
        if server_button {
            (server.clone(), BUTTON_TEXT, BUTTON_PAD)
        } else {
            (server.clone(), TEXT, 0.0)
        },
    ]);
    texts.extend(feeds.clone().map(|f| (f, BUTTON_TEXT, BUTTON_PAD)));
    if line.signed_in {
        texts.push((line.presence.to_string(), BUTTON_TEXT, BUTTON_PAD));
    }
    let fixed = texts.len();
    texts.extend(
        hints
            .iter()
            .map(|(k, n)| (format!("{k} {n}"), TEXT, HINT_PAD)),
    );
    let widths: Vec<f32> = texts
        .iter()
        .map(|(s, size, pad)| {
            let w = measure(s, *size, window, cx);
            if w > 0.0 { w + pad } else { 0.0 }
        })
        .collect();
    let all_keys = measure("All keys", BUTTON_TEXT, window, cx) + BUTTON_PAD;
    // The line's padding, and the gaps around the spacer and before All keys.
    let room = f32::from(crate::shell::sidebar::window_width(window)) - all_keys - 24.0 - 3.0 * GAP;
    let fits = fitting(&widths, room, GAP);
    let shown = |i: usize| fits.get(i).copied().unwrap_or(true);

    let text_part = |id: &'static str, words: String, name: String| {
        let whole: SharedString = name.clone().into();
        div()
            .id(id)
            .debug_selector(move || id.to_string())
            .role(Role::Status)
            .aria_label(name)
            .tooltip(move |w, cx| Tooltip::new(whole.clone()).build(w, cx))
            .flex_shrink_0()
            .whitespace_nowrap()
            .child(words)
    };
    let button_part = |id: &'static str, words: String, name: String, press: ui::OnPress| {
        ui::tagged(
            id,
            ui::button(id, words)
                .accessibility_label(name.clone())
                .tooltip(name)
                .on_press(move |w, cx| press(w, cx)),
        )
    };
    let go = |route: Route| -> ui::OnPress {
        std::rc::Rc::new(move |w, cx| crate::shell::navigate(route.clone(), w, cx))
    };
    let mut ix = 0;
    let mut next = || {
        let i = ix;
        ix += 1;
        shown(i)
    };
    let show_selection = line.selection.is_some() && next();
    let show_live = next();
    let show_server = next();
    let show_feeds = feeds.is_some() && next();
    let show_agent = line.signed_in && next();
    let hint_shown: Vec<bool> = (0..hints.len()).map(|i| shown(fixed + i)).collect();
    let shown_hints: Vec<(String, String)> = hints
        .into_iter()
        .zip(hint_shown)
        .filter_map(|(h, s)| s.then_some(h))
        .collect();
    let hint_label = shown_hints
        .iter()
        .map(|(k, n)| format!("{k} {n}"))
        .collect::<Vec<_>>()
        .join(", ");

    div()
        .id("status-line")
        .role(Role::Status)
        .aria_label("Status line")
        .flex()
        .items_center()
        .gap(px(GAP))
        .px_3()
        .py_1()
        .text_xs()
        .bg(hsla(t.status_line))
        .text_color(hsla(t.text_secondary))
        .border_t_1()
        .border_color(hsla(t.border))
        .children(line.selection.filter(|_| show_selection))
        .when(show_live, |d| {
            d.child(text_part("status-live", live.clone(), live.clone()))
        })
        .when(show_server, |d| {
            let name = server_words(line.session);
            if server_button {
                d.child(button_part(
                    "status-server",
                    server.clone(),
                    name,
                    go(Route::Settings {
                        section: "agents/devices".into(),
                    }),
                ))
            } else {
                d.child(text_part("status-server", server.clone(), name))
            }
        })
        .when_some(feeds.filter(|_| show_feeds), |d, words| {
            d.child(button_part(
                "status-feeds",
                words.clone(),
                words,
                go(Route::Settings {
                    section: "connections".into(),
                }),
            ))
        })
        .when(show_agent, |d| {
            d.child(button_part(
                "status-agent",
                line.presence.to_string(),
                format!("{}, show or hide the agent panel", line.presence),
                std::rc::Rc::new(|w, cx| w.dispatch_action(Box::new(ToggleAgentPanel), cx)),
            ))
        })
        .child(div().flex_1())
        .child(
            div()
                .id("status-hints")
                .role(Role::Status)
                .aria_label(format!("Keys: {hint_label}"))
                .flex()
                .flex_shrink_0()
                .whitespace_nowrap()
                .gap_3()
                .children(shown_hints.into_iter().map(|(k, n)| {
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
            ui::quiet_command_button("show-keys", "All keys", CommandId::ShowKeys)
                .on_click(|_, window, cx| window.dispatch_action(Box::new(ShowKeys), cx)),
        ))
}
