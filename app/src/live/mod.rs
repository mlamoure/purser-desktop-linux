//! Live updates (DESIGN.md §4, server #1331): one `/live` socket per app, through which every
//! visible view subscribes to the REST reads it shows.
//!
//! - [`protocol`]: the frames, close codes and retry delays (no I/O).
//! - [`registry`]: the subscriptions, their last ETags and which are read over REST (no I/O).
//! - [`driver`]: the socket on the network runtime: auth, re-auth, reconnect, polling fallback.
//! - [`glow`]: merging a register update and the glow of changed rows (no I/O).
//! - This module: the GPUI side, [`LiveHub`], an app-wide entity views subscribe through.
//!
//! # Using it from a view
//!
//! ```no_run
//! use gpui::Context;
//! use purser_desktop::live::{self, LiveEvent, protocol::query};
//!
//! struct Register {
//!     live: Option<live::Subscription>,
//! }
//!
//! impl Register {
//!     fn open(&mut self, cx: &mut Context<Self>) {
//!         // Subscribe while the view is open; dropping the guard unsubscribes.
//!         let q = query(&[("account", "Everyday Checking"), ("limit", "200")]);
//!         self.live = Some(live::subscribe(cx, "register", "/transactions", q));
//!         // Hear its answers (and the row notices, for the glow).
//!         cx.subscribe(&live::hub(cx), |this, _hub, ev: &LiveEvent, cx| {
//!             if let LiveEvent::Answer { id, .. } = ev
//!                 && this.live.as_ref().is_some_and(|s| s.id() == id)
//!             {
//!                 // Merge the answer's rows here, then redraw.
//!                 cx.notify();
//!             }
//!         })
//!         .detach();
//!     }
//! }
//! ```
//!
//! Answers carry the REST status and body as the GET would; a view filters them by its
//! subscription's [`Subscription::id`]. The status line reads [`status_words`].

pub mod driver;
pub mod glow;
pub mod protocol;
pub mod registry;

use crate::net::Server;
use crate::report;
use driver::{Command, Event, State};
use gpui::{App, AppContext as _, Context, Entity, EventEmitter, Global};
use protocol::{Changed, Query};
use registry::Note;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

/// What views hear from the hub.
#[derive(Clone, Debug)]
pub enum LiveEvent {
    /// A subscription's answer: the REST status and body. `first`: the first answer since
    /// subscribing (or a fresh snapshot); otherwise a change.
    Answer {
        id: String,
        status: u16,
        body: Arc<serde_json::Value>,
        first: bool,
    },
    /// Rows a write changed (ids only), before the updates it causes.
    Changed(Changed),
    /// The server wants the current token within 30 seconds (`auth_required`).
    TokenNeeded,
    /// The socket closed with 4401: refresh, or sign in again.
    Unauthorized,
    /// The status line's words changed.
    StateChanged,
}

/// The hub's state as the status line shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Status {
    /// Not signed in, or synthetic data: no socket.
    Off,
    Live(State),
}

#[derive(Default)]
struct Shared {
    wanted: BTreeMap<String, (String, Query)>,
    commands: Option<async_channel::Sender<Command>>,
}

/// The app's live updates: the socket's state and the subscriptions views hold.
pub struct LiveHub {
    status: Status,
    shared: Arc<Mutex<Shared>>,
    /// Bumped on every start and stop, so a stopped driver's late events are ignored.
    generation: u64,
}

impl EventEmitter<LiveEvent> for LiveHub {}

struct LiveGlobal(Entity<LiveHub>);
impl Global for LiveGlobal {}

/// Make the hub (once per app).
pub fn init(cx: &mut App) {
    if cx.try_global::<LiveGlobal>().is_some() {
        return;
    }
    let hub = cx.new(|_| LiveHub {
        status: Status::Off,
        shared: Arc::default(),
        generation: 0,
    });
    cx.set_global(LiveGlobal(hub));
}

/// The hub entity, to `cx.subscribe` to its events.
pub fn hub(cx: &App) -> Entity<LiveHub> {
    cx.global::<LiveGlobal>().0.clone()
}

/// Subscribe to a GET while the returned guard lives. `name` is a readable prefix; the id is
/// made unique.
pub fn subscribe(cx: &App, name: &str, path: &str, query: Query) -> Subscription {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let mut prefix: String = name.chars().take(protocol::MAX_ID_LEN - 21).collect();
    prefix.push('-');
    let id = format!("{prefix}{n}");
    let shared = hub(cx).read(cx).shared.clone();
    {
        let mut s = shared.lock().expect("live state");
        s.wanted
            .insert(id.clone(), (path.to_string(), query.clone()));
        if let Some(tx) = &s.commands {
            let _ = tx.try_send(Command::Subscribe {
                id: id.clone(),
                path: path.to_string(),
                query,
            });
        }
    }
    Subscription { id, shared }
}

/// A view's subscription; dropping it unsubscribes.
pub struct Subscription {
    id: String,
    shared: Arc<Mutex<Shared>>,
}

impl Subscription {
    pub fn id(&self) -> &str {
        &self.id
    }
}

impl Drop for Subscription {
    fn drop(&mut self) {
        if let Ok(mut s) = self.shared.lock() {
            s.wanted.remove(&self.id);
            if let Some(tx) = &s.commands {
                let _ = tx.try_send(Command::Unsubscribe {
                    id: self.id.clone(),
                });
            }
        }
    }
}

/// Open the socket for a signed-in server (replacing any earlier one).
pub fn start(server: Server, token: String, cx: &mut App) {
    hub(cx).update(cx, |h, cx| h.start(server, token, cx));
}

/// Close the socket (signed out). Subscriptions stay wanted for the next start.
pub fn stop(cx: &mut App) {
    hub(cx).update(cx, |h, cx| h.stop(cx));
}

/// A fresh access token (a refresh): the socket sends it in an `auth` frame.
pub fn set_token(token: String, cx: &App) {
    if let Some(g) = cx.try_global::<LiveGlobal>()
        && let Some(tx) = &g.0.read(cx).shared.lock().expect("live state").commands
    {
        let _ = tx.try_send(Command::SetToken(token));
    }
}

pub fn status(cx: &App) -> Status {
    cx.try_global::<LiveGlobal>()
        .map(|g| g.0.read(cx).status.clone())
        .unwrap_or(Status::Off)
}

/// The status line's live part (DESIGN.md §4).
pub fn status_words(cx: &App) -> String {
    words(&status(cx))
}

pub fn words(status: &Status) -> String {
    match status {
        Status::Off => "Live updates: off".into(),
        Status::Live(State::Connecting) => "Live updates: connecting".into(),
        Status::Live(State::Open) => "Live updates: on".into(),
        Status::Live(State::Reconnecting(_)) => "Live updates: reconnecting".into(),
        Status::Live(State::Unavailable(_)) => {
            "Live updates unavailable, refreshing every 30 seconds".into()
        }
        Status::Live(State::Unauthorized) => "Live updates: paused, signing in again".into(),
    }
}

impl LiveHub {
    pub fn status(&self) -> &Status {
        &self.status
    }

    fn set_status(&mut self, status: Status, cx: &mut Context<Self>) {
        if self.status == status {
            return;
        }
        let (state, reason) = match &status {
            Status::Off => ("off", None),
            Status::Live(State::Connecting) => ("connecting", None),
            Status::Live(State::Open) => ("open", None),
            Status::Live(State::Reconnecting(r)) => ("reconnecting", Some(r.clone())),
            Status::Live(State::Unavailable(r)) => ("unavailable", Some(r.clone())),
            Status::Live(State::Unauthorized) => ("unauthorized", None),
        };
        report::event(
            cx,
            "live_state",
            serde_json::json!({"state": state, "reason": reason, "words": words(&status)}),
        );
        self.status = status;
        cx.emit(LiveEvent::StateChanged);
        cx.notify();
    }

    fn start(&mut self, server: Server, token: String, cx: &mut Context<Self>) {
        self.stop(cx);
        self.generation += 1;
        let generation = self.generation;
        let (tx, commands) = async_channel::unbounded();
        let (events_tx, events) = async_channel::unbounded();
        {
            let mut s = self.shared.lock().expect("live state");
            for (id, (path, query)) in &s.wanted {
                let _ = tx.try_send(Command::Subscribe {
                    id: id.clone(),
                    path: path.clone(),
                    query: query.clone(),
                });
            }
            s.commands = Some(tx);
        }
        driver::spawn(server, token, commands, events_tx);
        self.set_status(Status::Live(State::Connecting), cx);
        cx.spawn(async move |this, cx| {
            while let Ok(ev) = events.recv().await {
                let alive = this
                    .update(cx, |h, cx| {
                        if h.generation == generation {
                            h.on_event(ev, cx);
                        }
                    })
                    .is_ok();
                if !alive {
                    break;
                }
            }
        })
        .detach();
    }

    fn stop(&mut self, cx: &mut Context<Self>) {
        // Dropping the only sender ends the driver, which closes the socket.
        self.shared.lock().expect("live state").commands = None;
        self.generation += 1;
        self.set_status(Status::Off, cx);
    }

    fn on_event(&mut self, ev: Event, cx: &mut Context<Self>) {
        match ev {
            Event::State(s) => self.set_status(Status::Live(s), cx),
            Event::Note(Note::Answer { answer, first }) => {
                report::event(
                    cx,
                    "live_answer",
                    serde_json::json!({"id": answer.id, "status": answer.status, "first": first,
                        "via": if answer.etag.is_empty() { "rest" } else { "socket" }}),
                );
                cx.emit(LiveEvent::Answer {
                    id: answer.id,
                    status: answer.status,
                    body: Arc::new(answer.body),
                    first,
                });
            }
            Event::Note(Note::Unchanged { id }) => {
                report::event(cx, "live_unchanged", serde_json::json!({"id": id}));
            }
            Event::Note(Note::MovedToRest { id, code }) => {
                report::event(
                    cx,
                    "live_read_over_rest",
                    serde_json::json!({"id": id, "code": code}),
                );
            }
            Event::Changed(c) => {
                report::event(
                    cx,
                    "live_changed",
                    serde_json::json!({"entities": c.entities.len(), "bulk": c.bulk, "by_agent": c.by_agent()}),
                );
                cx.emit(LiveEvent::Changed(c));
            }
            Event::TokenNeeded => {
                report::event(cx, "live_auth_required", serde_json::json!({}));
                cx.emit(LiveEvent::TokenNeeded);
            }
            Event::Reauthenticated => {
                report::event(cx, "live_reauthenticated", serde_json::json!({}));
            }
            Event::Unauthorized => {
                report::event(cx, "live_unauthorized", serde_json::json!({}));
                cx.emit(LiveEvent::Unauthorized);
            }
            Event::Log(what, data) => report::event(cx, &what, data),
        }
    }
}
