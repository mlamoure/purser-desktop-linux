//! The Connect screen (DESIGN.md §3): shown in place of the sidebar, agent bar and page while
//! the app has no signed-in server. Its steps and words are [`crate::connect`]; its actions are
//! [`AppState`]'s. Keyboard: Tab moves between the controls, Enter in a field submits it, Enter
//! on a button presses it, Esc goes back (Cancel).
//!
//! ```text
//!        Connect to your Purser
//!        In Purser on the web, open Settings → Agents & API → Signed-in devices → Connect a device …
//!        Connection link or server address
//!        [ purser://connect?url=https://…                        ]
//!        [Continue]
//! ```

mod reset;
mod setup;
use crate::appearance::{hsla, tokens};
use crate::auth::{self, format_fingerprint, spoken_fingerprint};
use crate::commands::{CONNECT, Dismiss};
use crate::connect::{self, Step};
use crate::report;
use crate::shell::state::AppState;
use crate::ui;
use crate::ui::PressExt as _;
use gpui::{
    App, AppContext as _, Context, Entity, FocusHandle, Focusable, IntoElement, Render, Role,
    SharedString, Window, div, prelude::*, px,
};
use gpui_component::button::ButtonVariants as _;
use gpui_component::input::{Input, InputEvent, InputState};

pub struct ConnectScreen {
    setup: setup::Setup,
    reset: Option<reset::State>,
    setup_epoch: u64,
    state: Entity<AppState>,
    link: Entity<InputState>,
    device: Entity<InputState>,
    focus: FocusHandle,
    /// The step last drawn, to move the focus when it changes.
    shown: &'static str,
    /// A `purser://connect` link on the clipboard when the first screen showed, to offer.
    clipboard: Option<String>,
    /// "Copied." beside Copy sign-in link, after a copy.
    copied: bool,
}

impl ConnectScreen {
    pub fn new(state: Entity<AppState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let link =
            cx.new(|cx| InputState::new(window, cx).placeholder("purser://connect?url=https://…"));
        let device_name = state.read(cx).device_name.clone();
        let device = cx.new(|cx| {
            let mut s = InputState::new(window, cx).placeholder(auth::default_device_name());
            s.set_value(device_name, window, cx);
            s
        });
        cx.subscribe_in(&link, window, |this, _, ev: &InputEvent, window, cx| {
            if let InputEvent::PressEnter { .. } = ev {
                this.submit_link(window, cx);
            }
        })
        .detach();
        cx.subscribe_in(
            &device,
            window,
            |this, input, ev: &InputEvent, _, cx| match ev {
                InputEvent::Change => {
                    let v = input.read(cx).value().to_string();
                    this.state.update(cx, |s, _| s.set_device_name(&v));
                }
                InputEvent::PressEnter { .. } => this.sign_in(cx),
                _ => {}
            },
        )
        .detach();
        cx.observe_in(&state, window, |this, _, w, cx| {
            this.setup_transition(w, cx)
        })
        .detach();
        ConnectScreen {
            setup: setup::Setup::Initial,
            reset: None,
            setup_epoch: 0,
            state,
            link,
            device,
            focus: cx.focus_handle().tab_stop(true),
            shown: "",
            clipboard: None,
            copied: false,
        }
    }

    pub fn link_input(&self) -> &Entity<InputState> {
        &self.link
    }

    pub fn device_input(&self) -> &Entity<InputState> {
        &self.device
    }

    fn submit_link(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let text = self.link.read(cx).value().to_string();
        self.state.update(cx, |s, cx| s.submit_link(&text, cx));
    }

    fn sign_in(&mut self, cx: &mut Context<Self>) {
        self.state.update(cx, |s, cx| s.sign_in(cx));
    }

    fn cancel(&mut self, cx: &mut Context<Self>) {
        if self.cancel_reset(cx) {
            return;
        }
        if matches!(self.setup, setup::Setup::Form { .. }) {
            self.setup = setup::Setup::Deferred;
            self.shown = "";
            cx.notify();
            return;
        }
        self.state.update(cx, |s, cx| match s.step {
            Step::Waiting => s.cancel_sign_in(cx),
            Step::Checking { .. } | Step::Confirm { .. } => s.cancel_link(cx),
            _ => {}
        });
    }

    /// Put the focus where the step's first action is, once per step.
    fn focus_step(&mut self, step: &Step, window: &mut Window, cx: &mut Context<Self>) {
        if self.shown == step.kind() {
            return;
        }
        self.shown = step.kind();
        self.copied = false;
        // The first screen offers a connection link the person copied (from the web's Connect a
        // device, or the command's output). The clipboard is read here, on this computer only.
        self.clipboard = match step {
            Step::Link { .. } => cx
                .read_from_clipboard()
                .and_then(|c| c.text())
                .and_then(|t| connect::clipboard_link(&t)),
            _ => None,
        };
        let target = match step {
            Step::Link { .. } => Some(self.link.read(cx).focus_handle(cx)),
            Step::SignIn { .. } => match &self.reset {
                Some(reset::State::Form { fields, .. }) => {
                    Some(fields[0].read(cx).focus_handle(cx))
                }
                Some(reset::State::Submitting) => Some(self.focus.clone()),
                _ => self.setup_focus(cx),
            },
            Step::Done => None,
            _ => Some(self.focus.clone()),
        };
        if let Some(t) = target {
            window.defer(cx, move |window, cx| window.focus(&t, cx));
        }
    }

    fn text(&self, id: &'static str, words: impl Into<SharedString>, cx: &App) -> impl IntoElement {
        let words: SharedString = words.into();
        let t = tokens(cx);
        div()
            .id(id)
            .role(Role::Paragraph)
            .aria_label(words.clone())
            .text_sm()
            .text_color(hsla(t.text_secondary))
            .child(words)
    }

    fn alert(&self, id: &'static str, words: &str, cx: &App) -> impl IntoElement {
        let t = tokens(cx);
        div()
            .id(id)
            .role(Role::Alert)
            .aria_label(SharedString::from(words.to_string()))
            .text_sm()
            .p_2()
            .rounded_md()
            .border_1()
            .border_color(hsla(t.negative))
            .text_color(hsla(t.negative))
            .child(words.to_string())
    }

    fn notice(&self, id: &'static str, words: &str, cx: &App) -> impl IntoElement {
        let t = tokens(cx);
        div()
            .id(id)
            .role(Role::Status)
            .aria_label(SharedString::from(words.to_string()))
            .text_sm()
            .p_2()
            .rounded_md()
            .border_1()
            .border_color(hsla(t.warning))
            .child(words.to_string())
    }

    fn field(
        &self,
        id: &'static str,
        label: &str,
        value: String,
        spoken: String,
        mono: bool,
        cx: &App,
    ) -> impl IntoElement {
        let t = tokens(cx);
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(ui::section_label(label.to_string(), cx))
            .child(
                div()
                    .id(id)
                    .role(Role::Paragraph)
                    .aria_label(SharedString::from(format!("{label}: {spoken}")))
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .bg(hsla(t.surface))
                    .border_1()
                    .border_color(hsla(t.border))
                    .text_sm()
                    .when(mono, |d| d.font_family(crate::fonts::monospace()))
                    .child(value),
            )
    }

    fn input(
        &self,
        id: &'static str,
        label: &str,
        input: &Entity<InputState>,
        cx: &App,
    ) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(ui::section_label(label.to_string(), cx))
            .child(
                div()
                    .debug_selector(move || id.to_string())
                    .child(Input::new(input).aria_label(label.to_string())),
            )
    }

    fn body(&mut self, step: &Step, cx: &mut Context<Self>) -> Vec<gpui::AnyElement> {
        let state = self.state.read(cx);
        let host = state.server_words();
        let keyring = state.keyring_problem.clone();
        let mut out: Vec<gpui::AnyElement> = Vec::new();
        match step {
            Step::Link { error } => {
                out.push(
                    ui::heading("connect-heading", 1, connect::TITLE)
                        .text_xl()
                        .into_any_element(),
                );
                out.push(
                    self.text("connect-help", connect::LINK_HELP, cx)
                        .into_any_element(),
                );
                out.push(
                    self.text("connect-new-server", connect::NEW_SERVER_HELP, cx)
                        .into_any_element(),
                );
                if let Some(link) = self.clipboard.clone() {
                    out.push(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_2()
                            .child(self.notice(
                                "connect-clipboard",
                                &connect::clipboard_words(&link),
                                cx,
                            ))
                            .child(ui::tagged(
                                "connect-use-clipboard",
                                ui::button("connect-use-clipboard", "Use this link").on_press(
                                    ui::pressed(cx, move |this, _, cx| {
                                        let link = link.clone();
                                        this.clipboard = None;
                                        this.state.update(cx, |s, cx| s.submit_link(&link, cx));
                                    }),
                                ),
                            ))
                            .into_any_element(),
                    );
                }
                out.push(
                    self.input("connect-link", connect::LINK_LABEL, &self.link, cx)
                        .into_any_element(),
                );
                if let Some(e) = error {
                    out.push(self.alert("connect-error", e, cx).into_any_element());
                }
                out.push(
                    div()
                        .flex()
                        .child(ui::tagged(
                            "connect-continue",
                            ui::button("connect-continue", "Continue")
                                .primary()
                                .on_press(ui::pressed(cx, |this, w, cx| this.submit_link(w, cx))),
                        ))
                        .into_any_element(),
                );
            }
            Step::Checking { link } => {
                out.push(
                    ui::heading("connect-heading", 1, connect::TITLE)
                        .text_xl()
                        .into_any_element(),
                );
                out.push(
                    self.text(
                        "connect-progress",
                        format!("Contacting {}…", link.host_line()),
                        cx,
                    )
                    .into_any_element(),
                );
                out.push(
                    div()
                        .flex()
                        .child(self.cancel_button(cx))
                        .into_any_element(),
                );
            }
            Step::Confirm {
                link,
                server_version,
                replaces,
            } => {
                out.push(
                    ui::heading("connect-heading", 1, connect::confirm_heading(link))
                        .text_xl()
                        .into_any_element(),
                );
                out.push(
                    self.field(
                        "connect-server",
                        "Server",
                        link.server.as_str().trim_end_matches('/').to_string(),
                        link.server.as_str().trim_end_matches('/').to_string(),
                        true,
                        cx,
                    )
                    .into_any_element(),
                );
                if let auth::Trust::PurserCa(fp) = link.trust {
                    out.push(
                        self.field(
                            "connect-fingerprint",
                            "Certificate authority fingerprint",
                            format_fingerprint(&fp),
                            spoken_fingerprint(&fp),
                            true,
                            cx,
                        )
                        .into_any_element(),
                    );
                }
                if let Some(v) = server_version {
                    out.push(
                        self.text("connect-version", format!("Purser {v}"), cx)
                            .into_any_element(),
                    );
                }
                out.push(
                    self.text("connect-confirm-help", connect::CONFIRM_HELP, cx)
                        .into_any_element(),
                );
                if let Some(old) = replaces {
                    out.push(
                        self.notice("connect-replaces", &format!(
                            "This replaces {old}: Purser for Linux connects to one server at a time, \
                             and you will be signed out there."), cx)
                            .into_any_element(),
                    );
                }
                out.push(
                    div()
                        .flex()
                        .gap_2()
                        .child(ui::tagged(
                            "connect-trust",
                            ui::button("connect-trust", "Trust this server")
                                .primary()
                                .on_press(ui::pressed(cx, |this, _, cx| {
                                    this.state.update(cx, |s, cx| s.confirm(cx))
                                })),
                        ))
                        .child(self.cancel_button(cx))
                        .into_any_element(),
                );
            }
            Step::OpeningKeyring => {
                out.push(
                    ui::heading("connect-heading", 1, format!("Signing in to {host}"))
                        .text_xl()
                        .into_any_element(),
                );
                out.push(
                    self.text("connect-progress", "Opening your keyring…", cx)
                        .into_any_element(),
                );
            }
            Step::Resuming => {
                out.push(
                    ui::heading("connect-heading", 1, format!("Signing in to {host}"))
                        .text_xl()
                        .into_any_element(),
                );
                out.push(
                    self.text("connect-progress", format!("Signing in to {host}…"), cx)
                        .into_any_element(),
                );
            }
            Step::SignIn { notice, error } => {
                if self.reset_body(&host, &mut out, cx) || self.setup_body(&host, &mut out, cx) {
                    return out;
                }
                out.push(
                    ui::heading("connect-heading", 1, format!("Sign in to {host}"))
                        .text_xl()
                        .into_any_element(),
                );
                if let Some(n) = notice {
                    out.push(self.notice("connect-notice", n, cx).into_any_element());
                }
                out.push(
                    self.input("connect-device", connect::DEVICE_LABEL, &self.device, cx)
                        .into_any_element(),
                );
                out.push(
                    self.text("connect-device-help", connect::DEVICE_HELP, cx)
                        .into_any_element(),
                );
                out.push(
                    self.text("connect-sign-in-help", connect::sign_in_help(&host), cx)
                        .into_any_element(),
                );
                if let Some(e) = error {
                    out.push(self.alert("connect-error", e, cx).into_any_element());
                }
                if let Some(k) = keyring {
                    out.push(self.notice("connect-keyring", &k, cx).into_any_element());
                }
                out.push(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_2()
                        .child(ui::tagged(
                            "sign-in",
                            ui::button("sign-in", "Sign in with your browser")
                                .primary()
                                .on_press(ui::pressed(cx, |this, _, cx| this.sign_in(cx))),
                        ))
                        .child(ui::tagged(
                            "forgot-password",
                            ui::button("forgot-password", "Forgot your password?")
                                .on_press(ui::pressed(cx, |p, w, cx| p.reset_form(None, w, cx))),
                        ))
                        .child(self.forget_button(cx))
                        .into_any_element(),
                );
            }
            Step::Waiting => {
                out.push(
                    ui::heading("connect-heading", 1, format!("Sign in to {host}"))
                        .text_xl()
                        .into_any_element(),
                );
                out.push(
                    self.text("connect-progress", connect::waiting_words(&host), cx)
                        .into_any_element(),
                );
                let url = self.state.read(cx).sign_in_url.clone();
                if url.is_some() {
                    out.push(
                        self.text("connect-waiting-help", connect::WAITING_HELP, cx)
                            .into_any_element(),
                    );
                }
                let mut buttons = div().flex().flex_wrap().items_center().gap_2();
                if let Some(url) = url {
                    let again = url.clone();
                    buttons = buttons
                        .child(ui::tagged(
                            "connect-open-again",
                            ui::button("connect-open-again", "Open the browser again").on_press(
                                ui::pressed(cx, move |_, _, cx| {
                                    let url = again.clone();
                                    cx.spawn(async move |_, _| {
                                        if let Err(e) = crate::desktop::open_uri(&url).await {
                                            log::warn!("the browser could not be opened: {e}");
                                        }
                                    })
                                    .detach();
                                }),
                            ),
                        ))
                        .child(ui::tagged(
                            "connect-copy-link",
                            ui::button("connect-copy-link", "Copy sign-in link").on_press(
                                ui::pressed(cx, move |this, _, cx| {
                                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                        url.clone(),
                                    ));
                                    this.copied = true;
                                    cx.notify();
                                }),
                            ),
                        ));
                    if self.copied {
                        buttons = buttons.child(self.text(
                            "connect-copied",
                            "Copied. Paste it into your browser.",
                            cx,
                        ));
                    }
                }
                out.push(buttons.child(self.cancel_button(cx)).into_any_element());
            }
            Step::Offline { error } => {
                out.push(
                    ui::heading("connect-heading", 1, format!("Could not sign in to {host}"))
                        .text_xl()
                        .into_any_element(),
                );
                out.push(self.alert("connect-error", error, cx).into_any_element());
                out.push(
                    div()
                        .flex()
                        .gap_2()
                        .child(ui::tagged(
                            "connect-retry",
                            ui::button("connect-retry", "Try again").primary().on_press(
                                ui::pressed(cx, |this, _, cx| {
                                    this.state.update(cx, |s, cx| s.retry(cx))
                                }),
                            ),
                        ))
                        .child(self.forget_button(cx))
                        .into_any_element(),
                );
            }
            Step::IdentityChanged { pinned, presented } => {
                out.push(
                    ui::heading("connect-heading", 1, connect::IDENTITY_HEADING)
                        .text_xl()
                        .into_any_element(),
                );
                out.push(
                    self.alert("connect-identity", &connect::identity_words(&host), cx)
                        .into_any_element(),
                );
                out.push(
                    self.field(
                        "connect-pinned",
                        "Paired certificate authority",
                        format_fingerprint(pinned),
                        spoken_fingerprint(pinned),
                        true,
                        cx,
                    )
                    .into_any_element(),
                );
                let (shown, spoken) = presented
                    .map(|p| (format_fingerprint(&p), spoken_fingerprint(&p)))
                    .unwrap_or_else(|| ("none".into(), "none".into()));
                out.push(
                    self.field(
                        "connect-presented",
                        "What the server presented",
                        shown,
                        spoken,
                        true,
                        cx,
                    )
                    .into_any_element(),
                );
                out.push(
                    div()
                        .flex()
                        .gap_2()
                        .child(ui::tagged(
                            "connect-retry",
                            ui::button("connect-retry", "Try again")
                                .on_press(ui::pressed(cx, |this, _, cx| {
                                    this.state.update(cx, |s, cx| s.retry(cx))
                                })),
                        ))
                        .child(ui::tagged(
                            "connect-repair",
                            ui::button("connect-repair", "Re-pair this server").on_press(
                                ui::pressed(cx, |this, _, cx| {
                                    this.state.update(cx, |s, cx| s.repair(cx))
                                }),
                            ),
                        ))
                        .into_any_element(),
                );
            }
            Step::Done => {}
        }
        out
    }

    fn cancel_button(&self, cx: &mut Context<Self>) -> impl IntoElement {
        ui::tagged(
            "connect-cancel",
            ui::button("connect-cancel", "Cancel")
                .on_press(ui::pressed(cx, |this, _, cx| this.cancel(cx))),
        )
    }

    fn forget_button(&self, cx: &mut Context<Self>) -> impl IntoElement {
        ui::tagged(
            "connect-forget",
            ui::button("connect-forget", "Connect to a different server").on_press(ui::pressed(
                cx,
                |this, _, cx| {
                    report::event(cx, "connect_forget_clicked", serde_json::json!({}));
                    this.state.update(cx, |s, cx| s.forget_server(cx))
                },
            )),
        )
    }
}

impl Focusable for ConnectScreen {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for ConnectScreen {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = tokens(cx);
        let step = self.state.read(cx).step.clone();
        if matches!(step, Step::SignIn { .. }) {
            if let Some(reset::State::Failed(error)) = &self.reset {
                self.reset_form(Some(error.clone()), window, cx);
            }
            self.prepare_setup(window, cx);
        }
        self.focus_step(&step, window, cx);
        let confirm = matches!(step, Step::Confirm { .. });
        let body = self.body(&step, cx);
        div()
            .id("connect")
            .role(Role::Main)
            .aria_label("Connect to your Purser")
            .key_context(CONNECT)
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &Dismiss, _, cx| this.cancel(cx)))
            .on_key_down(
                cx.listener(move |this, e: &gpui::KeyDownEvent, window, cx| {
                    // Enter on the screen itself (not in a field or on a button) takes the step's
                    // main action: Trust on Confirm.
                    if e.keystroke.key == "enter" && confirm && this.focus.is_focused(window) {
                        this.state.update(cx, |s, cx| s.confirm(cx));
                        cx.stop_propagation();
                    }
                }),
            )
            .size_full()
            .flex()
            .justify_center()
            .overflow_y_scroll()
            .bg(hsla(t.surface))
            .child(
                div()
                    .id("connect-card")
                    .w(px(560.0))
                    .max_w_full()
                    .mt(px(64.0))
                    .mb(px(32.0))
                    .p_6()
                    .flex()
                    .flex_col()
                    .gap_4()
                    .h_auto()
                    .self_start()
                    .rounded_lg()
                    .bg(hsla(t.raised))
                    .border_1()
                    .border_color(hsla(t.border))
                    .children(body),
            )
    }
}
