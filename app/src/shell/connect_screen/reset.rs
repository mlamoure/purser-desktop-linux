//! A password reset never authorizes this device. Drop all four inputs when
//! the reset is submitted or cancelled. Normal sign-in is a separate action.
use super::*;
use crate::net::{
    self,
    bootstrap::{self, ResetPassword},
};

pub(super) enum State {
    Form {
        fields: [Entity<InputState>; 4],
        error: Option<String>,
    },
    Submitting,
    Failed(String),
    Complete {
        revoked: bool,
    },
}
impl ConnectScreen {
    pub(super) fn reset_form(
        &mut self,
        error: Option<String>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let fields = std::array::from_fn(|i| cx.new(|cx| InputState::new(w, cx).masked(i > 0)));
        self.enter_fields(&fields, w, cx, Self::submit_reset);
        self.reset = Some(State::Form { fields, error });
        self.shown = "";
        cx.notify();
    }

    pub(super) fn enter_fields(
        &self,
        fields: &[Entity<InputState>],
        w: &mut Window,
        cx: &mut Context<Self>,
        submit: fn(&mut Self, &mut Context<Self>),
    ) {
        for (i, input) in fields.iter().enumerate() {
            let next = fields
                .get(i + 1)
                .map(|field| field.read(cx).focus_handle(cx));
            cx.subscribe_in(input, w, move |p, _, ev: &InputEvent, w, cx| {
                if matches!(ev, InputEvent::PressEnter { .. }) {
                    if let Some(handle) = &next {
                        w.focus(handle, cx)
                    } else {
                        submit(p, cx);
                    }
                }
            })
            .detach();
        }
    }

    pub(super) fn cancel_reset(&mut self, cx: &mut Context<Self>) -> bool {
        if matches!(self.reset, Some(State::Form { .. } | State::Failed(_))) {
            self.reset = None;
            self.shown = "";
            cx.notify();
            return true;
        }
        false
    }

    fn submit_reset(&mut self, cx: &mut Context<Self>) {
        let Some(State::Form {
            fields: [email, code, password, again],
            error,
        }) = &mut self.reset
        else {
            return;
        };
        let request = ResetPassword {
            email: email.read(cx).value().trim().to_string(),
            code: code.read(cx).value().trim().to_string(),
            new_password: password.read(cx).value().to_string(),
        };
        if let Err(e) = request.validate(&again.read(cx).value()) {
            *error = Some(e.into());
            cx.notify();
            return;
        }
        let state = self.state.read(cx);
        let Some(pair) = state.paired() else { return };
        if !state.can_sign_in() {
            return;
        }
        let link = pair.link.clone();
        self.reset = Some(State::Submitting);
        self.shown = "";
        let epoch = self.setup_epoch;
        let rx = net::spawn(bootstrap::reset(link, request));
        cx.spawn(async move |this, cx| {
            let result = rx.recv().await;
            this.update(cx, |p, cx| {
                if epoch != p.setup_epoch || !matches!(p.reset, Some(State::Submitting)) {
                    return;
                }
                p.reset = Some(match result {
                    Ok(Ok(revoked)) => State::Complete { revoked },
                    Ok(Err(e)) => State::Failed(e),
                    Err(_) => State::Failed(
                        "Could not confirm the password change. Try signing in again.".into(),
                    ),
                });
                p.shown = "";
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    pub(super) fn reset_body(
        &self,
        host: &str,
        out: &mut Vec<gpui::AnyElement>,
        cx: &mut Context<Self>,
    ) -> bool {
        match &self.reset {
            Some(State::Form { fields, error }) => {
                out.push(
                    ui::heading("reset-title", 1, format!("Reset your password on {host}"))
                        .text_xl()
                        .into_any_element(),
                );
                let help = "Ask an administrator for a one-time code in Settings → Users, or run docker compose exec purser purser reset-password you@example.com on the server.";
                out.push(self.text("reset-help", help, cx).into_any_element());
                out.push(self.notice("reset-impact","Changing your password ends your existing sign-ins. Sign in again to authorize this device. API tokens remain active.",cx).into_any_element());
                for ((id, label), input) in [
                    ("reset-email", "Email"),
                    ("reset-code", "One-time reset code"),
                    ("reset-password", "New password (8–1,024 characters)"),
                    ("reset-again", "Repeat new password"),
                ]
                .into_iter()
                .zip(fields)
                {
                    out.push(self.input(id, label, input, cx).into_any_element());
                }
                if let Some(e) = error {
                    out.push(
                        ui::tagged("reset-error", self.alert("reset-refused", e, cx))
                            .into_any_element(),
                    );
                }
                let submit = ui::button("reset-submit", "Set new password")
                    .primary()
                    .on_press(ui::pressed(cx, |p, _, cx| p.submit_reset(cx)));
                out.push(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_2()
                        .child(ui::tagged("reset-submit", submit))
                        .child(self.cancel_button(cx))
                        .into_any_element(),
                );
                true
            }
            Some(State::Submitting) => {
                out.push(
                    self.text("reset-submitting", "Changing your password…", cx)
                        .into_any_element(),
                );
                true
            }
            Some(State::Complete { revoked }) => {
                out.push(
                    self.text(
                        "reset-complete",
                        "Password changed. Sign in with your new password.",
                        cx,
                    )
                    .into_any_element(),
                );
                if !revoked {
                    out.push(self.notice("reset-revoke","Could not confirm the temporary session was closed. Check signed-in devices after signing in.",cx).into_any_element());
                }
                false
            }
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{Modifiers, TestAppContext};
    use gpui_component::Root;
    use std::{cell::RefCell, rc::Rc};

    #[gpui::test]
    fn enter_moves_through_reset_and_escape_discards_credentials(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_component::init(cx);
            let bindings = crate::commands::key_bindings(cx);
            cx.bind_keys(bindings);
        });
        let slot: Rc<RefCell<Option<Entity<ConnectScreen>>>> = Rc::default();
        let capture = slot.clone();
        let (_, view) = cx.add_window_view(move |window, cx| {
            let config = crate::config::Config {
                synthetic: true,
                synthetic_rows: 10,
                memory_secrets: true,
                watch_desktop: false,
                ..Default::default()
            };
            let shell = crate::shell::build(config, window, cx);
            let screen = shell.read(cx).connect_screen().clone();
            let state = shell.read(cx).state().clone();
            screen.update(cx, |p, _| p.setup = setup::Setup::Ready);
            state.update(cx, |state, cx| {
                state.step = Step::SignIn {
                    notice: None,
                    error: None,
                };
                cx.notify();
            });
            *capture.borrow_mut() = Some(screen);
            Root::new(shell, window, cx)
        });
        view.simulate_resize(gpui::size(px(1000.), px(1000.)));
        view.run_until_parked();
        let screen = slot.borrow().clone().unwrap();
        let button = view.debug_bounds("forgot-password").unwrap();
        view.simulate_click(button.center(), Modifiers::none());
        view.run_until_parked();
        for ix in 0..4 {
            view.update(|w, cx| {
                let Some(State::Form { fields, .. }) = &screen.read(cx).reset else {
                    panic!("expected reset form")
                };
                assert!(
                    fields[ix].read(cx).focus_handle(cx).is_focused(w),
                    "focus field {ix}"
                );
            });
            view.simulate_keystrokes("enter");
            view.run_until_parked();
        }
        assert!(view.debug_bounds("reset-error").is_some());
        view.simulate_keystrokes("escape");
        view.run_until_parked();
        view.update(|w, cx| {
            let screen = screen.read(cx);
            assert!(screen.reset.is_none());
            assert!(screen.device.read(cx).focus_handle(cx).is_focused(w));
            assert!(matches!(screen.state.read(cx).step, Step::SignIn { .. }));
        });
    }
}
