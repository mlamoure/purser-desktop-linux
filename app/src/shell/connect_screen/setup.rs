//! Probe only after discovery and TLS confirmation. Keep the bootstrap form
//! scoped to this pairing attempt. The device still uses PKCE after setup.
use super::*;
use crate::{
    nav::Route,
    net::{
        self,
        bootstrap::{self, Admin, Created},
    },
    shell,
};

pub(super) enum Setup {
    Initial,
    Checking,
    Ready,
    ProbeFailed,
    Required(Option<&'static str>),
    Form {
        code: Entity<InputState>,
        email: Entity<InputState>,
        password: Entity<InputState>,
        error: Option<&'static str>,
    },
    Creating,
    Created(bool),
    Existing,
    Deferred,
}

impl ConnectScreen {
    pub(super) fn setup_transition(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !matches!(self.state.read(cx).step, Step::SignIn { .. }) {
            self.reset = None;
        }
        match self.state.read(cx).step {
            Step::Done if matches!(self.setup, Setup::Created(_)) => {
                self.setup = Setup::Initial;
                shell::navigate(
                    Route::Settings {
                        section: "setup".into(),
                    },
                    w,
                    cx,
                );
            }
            Step::SignIn { .. } => {}
            Step::Waiting if matches!(self.setup, Setup::Created(_)) => {}
            _ => {
                self.setup_epoch += 1;
                self.setup = Setup::Initial;
            }
        }
        cx.notify();
    }

    pub(super) fn setup_focus(&self, cx: &App) -> Option<FocusHandle> {
        Some(match &self.setup {
            Setup::Form { code, .. } => code.read(cx).focus_handle(cx),
            Setup::Checking | Setup::Creating => self.focus.clone(),
            _ => self.device.read(cx).focus_handle(cx),
        })
    }

    pub(super) fn prepare_setup(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Setup::Required(error) = self.setup {
            let fields = [true, false, true]
                .map(|masked| cx.new(|cx| InputState::new(w, cx).masked(masked)));
            self.enter_fields(&fields, w, cx, Self::create_admin);
            let [code, email, password] = fields;
            self.setup = Setup::Form {
                code,
                email,
                password,
                error,
            };
        } else if matches!(self.setup, Setup::Initial) {
            let Some(pair) = self.state.read(cx).paired() else {
                return;
            };
            let link = pair.link.clone();
            self.setup = Setup::Checking;
            self.setup_epoch += 1;
            let epoch = self.setup_epoch;
            let rx = net::spawn(bootstrap::needed(link));
            cx.spawn(async move |this, cx| {
                let result = rx.recv().await;
                this.update(cx, |p, cx| {
                    if p.setup_epoch != epoch {
                        return;
                    }
                    p.setup = match result {
                        Ok(Ok(true)) => Setup::Required(None),
                        Ok(Ok(false)) => Setup::Ready,
                        _ => Setup::ProbeFailed,
                    };
                    p.shown = "";
                    cx.notify();
                })
                .ok();
            })
            .detach();
        }
    }

    fn create_admin(&mut self, cx: &mut Context<Self>) {
        let Some(pair) = self.state.read(cx).paired() else {
            return;
        };
        let link = pair.link.clone();
        let Setup::Form {
            code,
            email,
            password,
            error,
        } = &mut self.setup
        else {
            return;
        };
        let admin = Admin {
            setup_code: code.read(cx).value().trim().to_string(),
            email: email.read(cx).value().trim().to_string(),
            password: password.read(cx).value().to_string(),
        };
        if admin.setup_code.is_empty()
            || admin.email.is_empty()
            || admin.password.chars().count() < 8
        {
            *error =
                Some("Enter your setup code, email and a password of at least eight characters.");
            cx.notify();
            return;
        }
        self.setup = Setup::Creating;
        let epoch = self.setup_epoch;
        let rx = net::spawn(bootstrap::create(link, admin));
        cx.spawn(async move |this, cx| {
            let result = rx.recv().await;
            this.update(cx, |p, cx| {
                if epoch != p.setup_epoch {
                    return;
                }
                p.setup = match result {
                    Ok(Ok(Created::New { revoked })) => Setup::Created(revoked),
                    Ok(Ok(Created::AlreadyConfigured)) => Setup::Existing,
                    Ok(Err(e)) => Setup::Required(Some(e)),
                    Err(_) => Setup::ProbeFailed,
                };
                p.shown = "";
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    pub(super) fn setup_body(
        &self,
        host: &str,
        out: &mut Vec<gpui::AnyElement>,
        cx: &mut Context<Self>,
    ) -> bool {
        match &self.setup {
            Setup::Checking => out.push(
                self.text(
                    "setup-check",
                    "Checking whether this server needs setup…",
                    cx,
                )
                .into_any_element(),
            ),
            Setup::Creating => {
                out.push(
                    self.text("setup-creating", "Creating the administrator account…", cx)
                        .into_any_element(),
                );
                return true;
            }
            Setup::Form {
                code,
                email,
                password,
                error,
            } => {
                out.push(
                    ui::heading("setup-heading", 1, format!("Set up {host}"))
                        .text_xl()
                        .into_any_element(),
                );
                out.push(self.text("setup-help","Create the first administrator. Find the one-time code in your server log. For Docker Compose run docker compose logs purser | grep setup_code. For Helm run kubectl logs deploy/purser-api | grep setup_code with your release name.",cx).into_any_element());
                out.push(
                    self.input("setup-code", "Setup code", code, cx)
                        .into_any_element(),
                );
                out.push(
                    self.input("setup-email", "Email", email, cx)
                        .into_any_element(),
                );
                out.push(
                    self.input(
                        "setup-password",
                        "Password (at least 8 characters)",
                        password,
                        cx,
                    )
                    .into_any_element(),
                );
                if let Some(e) = error {
                    out.push(self.alert("setup-error", e, cx).into_any_element());
                }
                out.push(
                    ui::tagged(
                        "setup-submit",
                        ui::button("setup-submit", "Create admin")
                            .primary()
                            .on_press(ui::pressed(cx, |p, _, cx| p.create_admin(cx))),
                    )
                    .into_any_element(),
                );
                out.push(self.retry_setup(cx).into_any_element());
                out.push(self.cancel_button(cx).into_any_element());
            }
            Setup::Deferred => {
                out.push(
                    ui::button("resume-admin", "Continue administrator setup")
                        .on_press(ui::pressed(cx, |p, _, cx| {
                            p.setup = Setup::Initial;
                            p.shown = "";
                            cx.notify();
                        }))
                        .into_any_element(),
                );
                return false;
            }
            Setup::Created(revoked) => {
                out.push(self.text("setup-created","Admin created. Sign in with the new account to record your encryption key and finish setup.",cx).into_any_element());
                if !revoked {
                    out.push(self.notice("setup-revoke","Could not confirm that the temporary setup session was closed. Check your signed-in devices after signing in.",cx).into_any_element());
                }
                return false;
            }
            Setup::Existing => {
                out.push(
                    self.notice(
                        "setup-existing",
                        "This server has already been set up. Use an existing account to sign in.",
                        cx,
                    )
                    .into_any_element(),
                );
                return false;
            }
            Setup::ProbeFailed => {
                out.push(self.notice("setup-probe-error","Could not check whether this server needs setup. You can still sign in with an existing account.",cx).into_any_element());
                out.push(self.retry_setup(cx).into_any_element());
                return false;
            }
            _ => return false,
        }
        out.push(self.forget_button(cx).into_any_element());
        true
    }

    fn retry_setup(&self, cx: &mut Context<Self>) -> impl IntoElement {
        ui::button("retry-setup", "Check setup status again").on_press(ui::pressed(
            cx,
            |p, _, cx| {
                p.setup = Setup::Initial;
                p.shown = "";
                cx.notify();
            },
        ))
    }
}
