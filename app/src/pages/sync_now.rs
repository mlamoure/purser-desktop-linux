//! Sync now, as the Accounts list and the Overview both offer it (server decision 237): one
//! request syncs every connection that is not removed; the button is switched off with the
//! next request's time once every connection used the day's requests (L30); the line under
//! the header says what the sync brought (`accounts::sync_line`, L29).
//!
//! A page holds a [`SyncNow`], gives it the connections it read, calls [`SyncNow::start`] from
//! its button and its `SyncNow` action, and passes the answer to [`SyncNow::finish`], then
//! reads its own data again.

use crate::accounts::{self, ApiConnection, SyncEntry, SyncLine};
use crate::appearance::{hsla, tokens};
use crate::commands::CommandId;
use crate::net::NetError;
use crate::report;
use crate::shell::state::AppState;
use crate::ui;
use gpui::{App, Entity, IntoElement, Role, div, prelude::*};
use gpui_component::Disableable as _;
use gpui_component::button::Button;
use std::time::{SystemTime, UNIX_EPOCH};

enum Sync {
    Idle,
    Running,
    Done(SyncLine),
    Failed(String),
}

/// What a started sync gives the page to wait for.
pub enum Pending {
    /// Already answered (synthetic data).
    Now(Result<Vec<SyncEntry>, NetError>),
    /// The server's answer, when it comes.
    Later(async_channel::Receiver<Result<Vec<SyncEntry>, NetError>>),
}

impl Pending {
    pub async fn answer(self) -> Result<Vec<SyncEntry>, NetError> {
        match self {
            Pending::Now(r) => r,
            Pending::Later(rx) => rx
                .recv()
                .await
                .unwrap_or_else(|e| Err(NetError::Other(e.to_string()))),
        }
    }
}

pub struct SyncNow {
    connections: Vec<ApiConnection>,
    sync: Sync,
}

impl Default for SyncNow {
    fn default() -> Self {
        SyncNow {
            connections: Vec::new(),
            sync: Sync::Idle,
        }
    }
}

impl SyncNow {
    pub fn set_connections(&mut self, connections: Vec<ApiConnection>) {
        self.connections = connections;
    }

    pub fn connections(&self) -> &[ApiConnection] {
        &self.connections
    }

    /// Signed out: nothing to sync, nothing said.
    pub fn clear(&mut self) {
        self.connections.clear();
        self.sync = Sync::Idle;
    }

    /// Whether the page offers Sync now: a connection that is not removed exists.
    pub fn offers(&self) -> bool {
        self.connections.iter().any(|c| c.is_live())
    }

    pub fn running(&self) -> bool {
        matches!(self.sync, Sync::Running)
    }

    fn live_connections(&self) -> Vec<ApiConnection> {
        self.connections
            .iter()
            .filter(|c| c.is_live())
            .cloned()
            .collect()
    }

    /// Why Sync now is switched off, once every connection used the day's requests.
    pub fn limit(&self) -> Option<String> {
        let now = unix_now();
        accounts::next_request(&self.live_connections(), now)
            .map(|next| accounts::limit_words(next, now, accounts::local_clock_words(next)))
    }

    /// Start a sync of every connection; `None` when there is nothing to wait for (none is
    /// offered, one is running, or the day's requests are used, which the line then says).
    pub fn start(&mut self, state: &Entity<AppState>, cx: &App) -> Option<Pending> {
        if !self.offers() || self.running() {
            return None;
        }
        if let Some(limit) = self.limit() {
            report::event(cx, "sync_now", serde_json::json!({"refused": limit}));
            self.sync = Sync::Failed(limit);
            return None;
        }
        self.sync = Sync::Running;
        report::event(cx, "sync_now", serde_json::json!({"started": true}));
        let s = state.read(cx);
        if s.config.synthetic {
            return Some(Pending::Now(Ok(synthetic_sync(&self.connections))));
        }
        let Some(api) = s.api.clone() else {
            self.sync = Sync::Idle;
            return None;
        };
        Some(Pending::Later(crate::net::spawn(async move {
            let v = api
                .send_json(reqwest::Method::POST, "/connections/sync", None)
                .await?;
            serde_json::from_value::<Vec<SyncEntry>>(v)
                .map_err(|e| NetError::Other(format!("POST /connections/sync: {e}")))
        })))
    }

    /// The sync's answer: the line it leaves; a revoked grant or a changed identity is the
    /// app's to handle; the sidebar's balances are read again.
    pub fn finish(
        &mut self,
        result: Result<Vec<SyncEntry>, NetError>,
        state: &Entity<AppState>,
        cx: &mut App,
    ) {
        match result {
            Ok(entries) => {
                let line = accounts::sync_line(&entries);
                report::event(cx, "sync_now", serde_json::json!({"result": line.text()}));
                self.sync = Sync::Done(line);
            }
            Err(e) => {
                let words = match &e {
                    NetError::Status(_, detail) if !detail.is_empty() => detail.clone(),
                    other => other.to_string(),
                };
                report::event(cx, "sync_now", serde_json::json!({"failed": words}));
                self.sync = Sync::Failed(format!("Sync failed: {words}"));
                state.update(cx, |s, cx| s.request_failed(&e, cx));
            }
        }
        state.update(cx, |s, cx| s.reload(cx));
    }

    /// The header's button ("Sync now", "Syncing…"), its tooltip the reason it is off or what
    /// it does; `None` when the page offers no sync.
    pub fn button(&self) -> Option<Button> {
        if !self.offers() {
            return None;
        }
        let running = self.running();
        let limit = self.limit();
        let label = if running { "Syncing…" } else { "Sync now" };
        let hint = limit
            .clone()
            .unwrap_or_else(|| "Syncs every connected account".into());
        Some(
            ui::command_button("page-sync-now", label, CommandId::SyncNow)
                .tooltip(hint)
                .disabled(running || limit.is_some()),
        )
    }

    /// The line a finished sync leaves (or why it did not run).
    pub fn result_el(&self, cx: &App) -> Option<impl IntoElement> {
        let t = tokens(cx);
        let (line, failed) = match &self.sync {
            Sync::Idle | Sync::Running => return None,
            Sync::Done(line) => (line.clone(), false),
            Sync::Failed(words) => (
                SyncLine {
                    summary: words.clone(),
                    ..Default::default()
                },
                true,
            ),
        };
        Some(
            div()
                .id("sync-result")
                .role(Role::Status)
                .aria_label(line.text())
                .flex()
                .flex_wrap()
                .text_sm()
                .text_color(hsla(if failed { t.negative } else { t.text_secondary }))
                .child(line.summary.clone())
                .children(
                    line.failed
                        .iter()
                        .map(|f| div().text_color(hsla(t.negative)).child(f.clone())),
                )
                .children(line.reported.clone()),
        )
    }
}

pub fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// One synthetic SimpleFIN connection, so Sync now can be tried without a server.
pub fn synthetic_connections() -> Vec<ApiConnection> {
    vec![ApiConnection {
        id: "syn-connection".into(),
        provider: "simplefin".into(),
        status: "active".into(),
        next_fetch_at: None,
        last_fetch_at: Some("2026-12-13T14:05:00Z".into()),
    }]
}

fn synthetic_sync(connections: &[ApiConnection]) -> Vec<SyncEntry> {
    connections
        .iter()
        .filter(|c| c.is_live())
        .map(|c| SyncEntry {
            connection_id: c.id.clone(),
            provider: c.provider.clone(),
            ok: true,
            ..Default::default()
        })
        .collect()
}
