//! Resume first run after PKCE, or from Security. The key is never a watched
//! read or an agent anchor. It lives only on this page, after explicit reveal.
use super::Page;
use crate::{
    grant::Grant,
    kit::{
        controls,
        notice::{self, Notice},
    },
    nav::Route,
    net,
    shell::{self, agent_panel::Anchor, state::AppState},
    ui::{self, PressExt as _},
};
use gpui::{
    App, ClipboardItem, Context, Entity, FocusHandle, Focusable, Render, Window, div, prelude::*,
};
use serde::Deserialize;
use serde_json::Value;
use std::sync::Arc;

#[derive(Deserialize)]
struct Feed {
    id: String,
    last_fetch_at: Option<String>,
}
#[derive(Deserialize)]
struct Account {
    mapped_account_id: Option<String>,
    ignored: bool,
    name: Option<String>,
    org: Option<String>,
}
#[derive(Deserialize)]
struct Token {
    kind: String,
}
#[derive(Default)]
pub(super) struct Progress {
    recorded: Option<bool>,
    agent: Option<bool>,
    feeds: Option<usize>,
    mapped: usize,
    waiting: Vec<String>,
    incomplete: bool,
    /// This device may not use the person's role until it signs in again (L113).
    refused: bool,
}
impl Progress {
    fn add(&mut self, accounts: Vec<Account>) {
        for a in accounts {
            if a.mapped_account_id.is_some() {
                self.mapped += 1
            } else if !a.ignored {
                self.waiting
                    .push(a.name.or(a.org).unwrap_or_else(|| "Unnamed account".into()));
            }
        }
    }
    async fn load(api: &Grant) -> Self {
        let (config, tokens, connections) = tokio::join!(
            api.get_json::<Value>("/config"),
            api.get_list::<Token>("/tokens"),
            api.get_list::<Feed>("/connections")
        );
        let mut p = Self {
            refused: config.as_ref().is_err_and(notice::must_sign_in_again),
            recorded: config.ok().and_then(|v| {
                v["encryption"]
                    .get("key_acknowledged_at")
                    .map(|d| !d.is_null())
            }),
            agent: tokens.ok().map(|rows| rows.iter().any(|t| t.kind == "api")),
            ..Self::default()
        };
        if let Ok(feeds) = connections {
            p.feeds = Some(feeds.len());
            for f in feeds.into_iter().filter(|f| f.last_fetch_at.is_some()) {
                match api
                    .get_list::<Account>(&format!("/connections/{}/discovered", f.id))
                    .await
                {
                    Ok(accounts) => p.add(accounts),
                    Err(_) => p.incomplete = true,
                }
            }
        }
        p
    }
}

struct Key {
    value: String,
    fingerprint: String,
    stored: bool,
    copied: bool,
}
enum Reveal {
    Recorded,
    Visible(Key),
}
fn key_response(status: u16, mut body: Value) -> Result<Reveal, &'static str> {
    match status {
        410 => Ok(Reveal::Recorded),
        403 if notice::must_sign_in_again(&net::NetError::Status(status, body.to_string())) => {
            Err(notice::SIGN_IN_AGAIN)
        }
        403 => Err(
            "This server did not authorize access to the encryption key. Check your administrator role and device permissions.",
        ),
        200 => {
            let Some(Value::String(value)) = body.get_mut("key").map(Value::take) else {
                return Err("The server did not return an encryption key.");
            };
            let fingerprint = body["fingerprint"].as_str().unwrap_or_default();
            if value.is_empty() || fingerprint.is_empty() {
                return Err("The key or fingerprint was missing. Try again.");
            }
            Ok(Reveal::Visible(Key {
                value,
                fingerprint: fingerprint.into(),
                stored: false,
                copied: false,
            }))
        }
        _ => Err("Could not retrieve the encryption key. Check the connection and try again."),
    }
}

pub struct SetupPage {
    state: Entity<AppState>,
    focus: FocusHandle,
    progress: Progress,
    key: Option<Key>,
    error: Option<&'static str>,
    busy: bool,
    loading: bool,
    epoch: u64,
    session: Option<std::sync::Weak<Grant>>,
}

impl SetupPage {
    pub fn new(state: Entity<AppState>, _: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe(&state, |p, _, cx| {
            let current = p.state.read(cx).api.as_ref().map(Arc::downgrade);
            let same = match (&p.session, current) {
                (Some(previous), Some(active)) => previous.ptr_eq(&active),
                (None, None) => true,
                _ => false,
            };
            if !same {
                p.reload(cx)
            }
        })
        .detach();
        let mut page = Self {
            state,
            focus: cx.focus_handle().tab_stop(true),
            progress: Progress::default(),
            key: None,
            error: None,
            busy: false,
            loading: false,
            epoch: 0,
            session: None,
        };
        page.reload(cx);
        page
    }
    fn reload(&mut self, cx: &mut Context<Self>) {
        self.key = None;
        self.progress = Progress::default();
        self.epoch += 1;
        self.busy = false;
        self.loading = false;
        self.error = None;
        self.session = self.state.read(cx).api.as_ref().map(Arc::downgrade);
        let Some(api) = self.state.read(cx).api.clone() else {
            self.error = Some("Sign in to check setup progress.");
            cx.notify();
            return;
        };
        // The key action must remain available even while optional feeds
        // are slow. Do not cancel in-flight grant refreshes.
        self.loading = true;
        let epoch = self.epoch;
        let rx = net::spawn(async move { Progress::load(&api).await });
        cx.spawn(async move |this, cx| {
            let result = rx.recv().await;
            this.update(cx, |page, cx| {
                if page.epoch != epoch {
                    return;
                }
                page.loading = false;
                match result {
                    Ok(mut p) => {
                        if page.progress.recorded == Some(true) {
                            p.recorded = Some(true);
                        }
                        page.progress = p;
                    }
                    Err(_) if page.error.is_none() => {
                        page.error = Some("Could not read setup progress.")
                    }
                    Err(_) => {}
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn key_request(&mut self, ack: bool, cx: &mut Context<Self>) {
        if self.busy || (ack && !self.key.as_ref().is_some_and(|k| k.stored)) {
            return;
        }
        let Some(api) = self.state.read(cx).api.clone() else {
            return;
        };
        if !self
            .session
            .as_ref()
            .is_some_and(|s| s.ptr_eq(&Arc::downgrade(&api)))
        {
            return;
        }
        self.error = None;
        self.busy = true;
        let epoch = self.epoch;
        let rx = net::spawn(async move {
            if ack {
                match api
                    .send_json_status(reqwest::Method::POST, "/auth/encryption-key/ack", None)
                    .await
                {
                    Ok((200..=299, _)) => Ok(Reveal::Recorded),
                    Ok((403, body)) => key_response(403, body),
                    _ => Err(
                        "Could not confirm storage. Check your connection and administrator access, then try again.",
                    ),
                }
            } else {
                match api
                    .send_json_status(reqwest::Method::GET, "/auth/encryption-key", None)
                    .await
                {
                    Ok((status, body)) => key_response(status, body),
                    Err(_) => Err(
                        "Could not request the encryption key. Check the connection and sign in again.",
                    ),
                }
            }
        });
        cx.spawn(async move |this, cx| {
            let result = rx.recv().await;
            this.update(cx, |page, cx| {
                if page.epoch != epoch {
                    return;
                }
                page.busy = false;
                match result {
                    Ok(Ok(Reveal::Recorded)) => {
                        page.progress.recorded = Some(true);
                        page.key = None;
                    }
                    Ok(Ok(Reveal::Visible(k))) => page.key = Some(k),
                    Ok(Err(e)) => page.error = Some(e),
                    Err(_) => page.error = Some("Request interrupted. Try again."),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }
}

impl Focusable for SetupPage {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}
impl Page for SetupPage {
    fn route(&self) -> Route {
        Route::Settings {
            section: "setup".into(),
        }
    }
    fn anchor(&self, _: &Window, _: &App) -> Option<Anchor> {
        None
    }
}
impl SetupPage {
    /// One step: its name, whether it is done, why it is open, and where it is done.
    #[allow(clippy::too_many_arguments)]
    fn step(
        &self,
        id: &'static str,
        title: &str,
        done: Option<bool>,
        detail: Option<String>,
        action: Option<(&'static str, Route)>,
        first: bool,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let t = crate::appearance::tokens(cx);
        let secondary = crate::appearance::hsla(t.text_secondary);
        div()
            .when(!first, |d| {
                d.border_t_1()
                    .border_color(crate::appearance::hsla(t.border))
            })
            .px_4()
            .py_3()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(title.to_string()),
                    )
                    .children(done.map(|d| {
                        if d {
                            controls::state_pill("Done", controls::Tone::Positive, cx)
                        } else {
                            controls::state_pill("To do", controls::Tone::Warning, cx)
                        }
                    })),
            )
            .children(detail.map(|d| div().text_sm().text_color(secondary).child(d)))
            .children(action.map(|(label, route)| {
                div().flex().child(ui::on_press(
                    controls::link(format!("setup-{id}"), label),
                    move |w, cx| shell::navigate(route.clone(), w, cx),
                ))
            }))
    }
}

impl Render for SetupPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = crate::appearance::tokens(cx);
        let secondary = crate::appearance::hsla(t.text_secondary);
        let mut body = crate::kit::layout::reading();
        if let Some(e) = self.error {
            body = body.child(Notice::error("setup-error", e));
        }
        let progress = &self.progress;
        // The key: revealed only on request, confirmed once stored (L102).
        let mut key_block = div().flex().flex_col().gap_2();
        if self.busy {
            key_block = key_block.child(
                div()
                    .text_sm()
                    .text_color(secondary)
                    .child("Contacting your server…"),
            );
        } else if let Some(key) = &self.key {
            let stored = key.stored;
            key_block = key_block
                .child(div().text_sm().child("Save this key in a password manager. Without it, restoring a backup cannot recover encrypted bank records, descriptions or audit history."))
                .child(
                    div()
                        .id("setup-key-value")
                        .p_2()
                        .rounded_md()
                        .border_1()
                        .border_color(crate::appearance::hsla(t.border))
                        .font_family(crate::fonts::monospace())
                        .child(key.value.clone()),
                )
                .child(div().text_sm().text_color(secondary).child(format!("Fingerprint: {}", key.fingerprint)))
                .child(Notice::warning("setup-clipboard", "Only copy on a trusted desktop. Clipboard managers may keep a copy."))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_2()
                        .child(
                            controls::button("copy-key", if key.copied { "Copied" } else { "Copy key" }, controls::Kind::Standard)
                                .on_press(ui::pressed(cx, |p: &mut Self, _, cx| {
                                    if let Some(k) = &mut p.key {
                                        cx.write_to_clipboard(ClipboardItem::new_string(k.value.clone()));
                                        k.copied = true;
                                        cx.notify();
                                    }
                                })),
                        )
                        .child(
                            controls::button("hide-key", "Hide without confirming", controls::Kind::Quiet).on_press(ui::pressed(cx, |p: &mut Self, _, cx| {
                                p.key = None;
                                p.error = None;
                                cx.notify();
                            })),
                        ),
                )
                .child(
                    controls::toggle_chip("stored", "I stored the key somewhere safe", stored).on_press(ui::pressed(cx, |p: &mut Self, _, cx| {
                        if let Some(k) = &mut p.key {
                            k.stored = !k.stored
                        }
                        cx.notify();
                    })),
                )
                .when(stored, |d| {
                    d.child(
                        div().flex().child(
                            controls::button("ack", "Confirm and stop showing this key", controls::Kind::Main)
                                .on_press(ui::pressed(cx, |p: &mut Self, _, cx| p.key_request(true, cx))),
                        ),
                    )
                });
        } else if progress.recorded != Some(true) {
            key_block = key_block.child(
                div().flex().child(
                    controls::button(
                        "show-key",
                        "Reveal encryption key…",
                        controls::Kind::Standard,
                    )
                    .on_press(ui::pressed(cx, |p: &mut Self, _, cx| {
                        p.key_request(false, cx)
                    })),
                ),
            );
        }
        let key_detail = if progress.recorded == Some(true) {
            "Storage confirmed. Purser no longer reveals this key.".to_string()
        } else if progress.refused {
            "Whether this instance's encryption key was saved could not be read. Without the key a restored backup cannot be read.".to_string()
        } else {
            "Nobody has confirmed saving this instance's encryption key. Without it a restored backup cannot be read. Reveal it only in private.".to_string()
        };
        let mut steps = div()
            .flex()
            .flex_col()
            .rounded_lg()
            .border_1()
            .border_color(crate::appearance::hsla(t.border))
            .bg(crate::appearance::hsla(t.raised))
            .child(
                self.step(
                    "key",
                    "Record your encryption key",
                    progress.recorded,
                    Some(key_detail),
                    None,
                    true,
                    cx,
                )
                .child(key_block),
            );
        if self.loading {
            body = body.child(steps).child(
                div()
                    .text_sm()
                    .text_color(secondary)
                    .child("Reading setup progress…"),
            );
            return div()
                .id("setup")
                .track_focus(&self.focus)
                .size_full()
                .overflow_y_scroll()
                .p_4()
                .child(body);
        }
        let connections = || Route::Settings {
            section: "connections".into(),
        };
        if let Some(n) = progress.feeds.filter(|_| !progress.incomplete) {
            let detail = if n == 0 {
                "No bank feed is connected, so nothing imports on its own.".to_string()
            } else {
                format!(
                    "{} · {} mapped",
                    crate::kit::values::plural(n as i64, "bank connection", "bank connections"),
                    crate::kit::values::plural(progress.mapped as i64, "account", "accounts")
                )
            };
            steps = steps.child(self.step(
                "feed",
                "Connect a SimpleFIN bank feed (optional)",
                Some(n > 0),
                Some(detail),
                Some(("Connect a feed", connections())),
                false,
                cx,
            ));
            if !progress.waiting.is_empty() || (n > 0 && progress.mapped == 0) {
                let detail = (!progress.waiting.is_empty()).then(|| {
                    format!(
                        "Not in Purser yet: {}. Map each to a Purser account, or ignore it.",
                        progress.waiting.join(", ")
                    )
                });
                steps = steps.child(self.step(
                    "map",
                    "Map your bank accounts",
                    Some(progress.waiting.is_empty()),
                    detail,
                    Some(("Map accounts", connections())),
                    false,
                    cx,
                ));
            }
        }
        if let Some(agent) = progress.agent {
            steps = steps.child(self.step(
                "agent",
                "Connect your AI agent",
                Some(agent),
                (!agent).then(|| {
                    "No agent token exists yet, so no agent can read or write this ledger."
                        .to_string()
                }),
                Some((
                    "Create a token",
                    Route::Settings {
                        section: "agents".into(),
                    },
                )),
                false,
                cx,
            ));
        }
        steps = steps.child(self.step(
            "history",
            "Import transaction history (optional)",
            None,
            Some("Older transactions from a CSV, QIF or Quicken file.".to_string()),
            Some(("Import a file", Route::Import)),
            false,
            cx,
        ));
        if progress.refused {
            // The key's own refusal above already says it.
            if self.error != Some(notice::SIGN_IN_AGAIN) {
                body = body.child(Notice::error("setup-refused", notice::SIGN_IN_AGAIN));
            }
        } else if progress.recorded.is_none()
            || progress.feeds.is_none()
            || progress.agent.is_none()
            || progress.incomplete
        {
            body = body.child(Notice::warning("setup-partial", "Some setup status is unavailable. Check server connectivity and administrator permissions."));
        }
        body = body
            .child(
                div()
                    .text_sm()
                    .text_color(secondary)
                    .child("Use Back to return here after each step."),
            )
            .child(steps)
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(
                        controls::button(
                            "done",
                            "Finish and open Overview",
                            controls::Kind::Standard,
                        )
                        .on_press(|w, cx| shell::navigate(Route::Overview, w, cx)),
                    )
                    .child(
                        controls::button("refresh", "Refresh status", controls::Kind::Quiet)
                            .on_press(ui::pressed(cx, |p: &mut Self, _, cx| p.reload(cx))),
                    ),
            );
        div()
            .id("setup")
            .track_focus(&self.focus)
            .size_full()
            .overflow_y_scroll()
            .p_4()
            .child(body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn only_a_successful_reveal_can_display_a_key() {
        let key = json!({"key":"fixture","fingerprint":"example"});
        assert!(matches!(
            key_response(410, key.clone()),
            Ok(Reveal::Recorded)
        ));
        assert!(key_response(403, key.clone()).is_err());
        assert!(key_response(200, json!({})).is_err());
        assert!(key_response(200, json!("unexpected HTML")).is_err());
        assert!(matches!(
            key_response(200, key),
            Ok(Reveal::Visible(Key {
                stored: false,
                copied: false,
                ..
            }))
        ));
    }
    #[test]
    fn mapping_status_excludes_ignored_accounts() {
        let mut p = Progress::default();
        p.add(
            serde_json::from_value(json!([
                {"ignored":true,"name":"ignored"},
                {"ignored":false,"mapped_account_id":"id"},
                {"ignored":false,"name":"waiting"}
            ]))
            .unwrap(),
        );
        assert_eq!(p.mapped, 1);
        assert_eq!(p.waiting, ["waiting"]);
    }
}
