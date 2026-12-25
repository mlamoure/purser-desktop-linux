//! About Purser (finding S4, L82): the app's name, version, licence, source and third-party
//! notices, which the web shows in every page's footer (`components/SourceFooter.tsx`). A dialog
//! over the dimmed window, reached from the palette ("About Purser") and the sidebar's About
//! button; Esc or Close dismisses it. The links open in the person's browser through the
//! desktop's portal: the app itself makes no call to them.

use crate::appearance::{hsla, tokens};
use crate::ui::{self, PressExt as _};
use gpui::{
    App, Context, EventEmitter, FocusHandle, Focusable, IntoElement, Render, Role, Window, div,
    prelude::*, rems,
};

pub enum AboutEvent {
    Dismissed,
}

/// The licence, as the web's footer names and links it (the repository's `LICENSE`).
pub const LICENCE: &str = "PolyForm Noncommercial 1.0.0";
pub const LICENCE_URL: &str = "https://polyformproject.org/licenses/noncommercial/1.0.0";
/// This app's source code.
pub const SOURCE_URL: &str = "https://github.com/mlamoure/purser-desktop-linux";

/// The libraries the app is built on that a person would recognise, with their licences. The
/// complete list of every crate's notice is not yet packaged with the app (see DESIGN.md L82).
pub const THIRD_PARTY: &[(&str, &str)] = &[
    ("GPUI", "Apache-2.0"),
    ("gpui-component", "Apache-2.0"),
    ("Lucide icons", "ISC"),
    ("rustls", "Apache-2.0, ISC or MIT"),
    ("Tokio", "MIT"),
    ("reqwest", "Apache-2.0 or MIT"),
    ("oo7 (Secret Service)", "MIT"),
    ("ashpd (desktop portals)", "MIT"),
];

/// The dialog's lines, in order (tests read them).
pub fn lines() -> Vec<String> {
    let mut out = vec![
        purser_release::APP_NAME.to_string(),
        format!("Version {}", env!("CARGO_PKG_VERSION")),
        format!("Purser is licensed under the {LICENCE}."),
        format!("Source code: {SOURCE_URL}"),
        "Third-party licences".to_string(),
    ];
    out.extend(THIRD_PARTY.iter().map(|(n, l)| format!("{n}: {l}")));
    out
}

pub struct About {
    focus: FocusHandle,
}

impl EventEmitter<AboutEvent> for About {}

impl About {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle().tab_stop(true);
        window.focus(&focus, cx);
        About { focus }
    }
}

impl Focusable for About {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

fn open(url: &'static str) {
    crate::net::spawn(async move {
        if let Err(e) = crate::desktop::open_uri(url).await {
            log::warn!("could not open {url}: {e}");
        }
    });
}

impl Render for About {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = tokens(cx);
        div()
            .id("about")
            .debug_selector(|| "about".into())
            .role(Role::Dialog)
            .aria_label("About Purser")
            .track_focus(&self.focus)
            .w(rems(30.0))
            .flex()
            .flex_col()
            .gap_3()
            .p_4()
            .rounded_lg()
            .border_1()
            .border_color(hsla(t.border))
            .bg(hsla(t.raised))
            .text_color(hsla(t.text))
            .text_sm()
            .child(
                ui::heading("about-heading", 2, purser_release::APP_NAME)
                    .text_xl()
                    .font_weight(gpui::FontWeight::BOLD),
            )
            .child(
                div()
                    .id("about-version")
                    .text_color(hsla(t.text_secondary))
                    .child(format!("Version {}", env!("CARGO_PKG_VERSION"))),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(format!("Purser is licensed under the {LICENCE}."))
                    .child(ui::tagged(
                        "about-licence",
                        ui::button("about-licence", "Licence").on_press(|_, _| open(LICENCE_URL)),
                    ))
                    .child(ui::tagged(
                        "about-source",
                        ui::button("about-source", "Source code").on_press(|_, _| open(SOURCE_URL)),
                    )),
            )
            .child(
                div()
                    .id("about-third-party")
                    .role(Role::List)
                    .aria_label("Third-party licences")
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(ui::heading(
                        "about-third-party-heading",
                        3,
                        "Third-party licences",
                    ))
                    .children(THIRD_PARTY.iter().enumerate().map(|(i, (name, licence))| {
                        div()
                            .id(("about-library", i))
                            .role(Role::ListItem)
                            .aria_label(format!("{name}: {licence}"))
                            .flex()
                            .gap_2()
                            .text_xs()
                            .child(div().flex_1().child(*name))
                            .child(div().text_color(hsla(t.text_secondary)).child(*licence))
                    })),
            )
            .child(
                div().flex().justify_end().child(ui::tagged(
                    "about-close",
                    ui::button("about-close", "Close")
                        .on_press(ui::pressed(cx, |_, _, cx| cx.emit(AboutEvent::Dismissed))),
                )),
            )
    }
}
