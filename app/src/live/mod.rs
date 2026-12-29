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

use crate::kit::notice;
use crate::net::{NetError, Server};
use crate::report;
use driver::{Command, Event, State};
use gpui::{App, AppContext as _, Context, Entity, EntityId, EventEmitter, Global, Task};
use protocol::{Changed, Query};
use registry::Note;
use std::collections::{BTreeMap, HashSet};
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
    /// A subscription nothing has answered yet could not be read over REST either (the server
    /// cannot be reached). Tried again until an [`LiveEvent::Answer`] comes.
    Failed { id: String, error: NetError },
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

/// A read a view holds a [`Subscription`] to.
struct Wanted {
    /// The view that shows it; none for a read the whole app shares.
    view: Option<EntityId>,
    path: String,
    query: Query,
}

impl Wanted {
    fn subscribe(&self, id: &str) -> Command {
        Command::Subscribe {
            id: id.to_string(),
            path: self.path.clone(),
            query: self.query.clone(),
        }
    }
}

#[derive(Default)]
struct Shared {
    wanted: BTreeMap<String, Wanted>,
    /// The views out of sight ([`set_hidden`]): their reads wait.
    hidden: HashSet<EntityId>,
    commands: Option<async_channel::Sender<Command>>,
}

impl Shared {
    fn is_hidden(&self, read: &Wanted) -> bool {
        read.view.is_some_and(|v| self.hidden.contains(&v))
    }
}

/// The app's live updates: the socket's state and the subscriptions views hold.
pub struct LiveHub {
    status: Status,
    shared: Arc<Mutex<Shared>>,
    /// Subscriptions nothing has answered yet, and why ([`LiveEvent::Failed`]).
    failed: BTreeMap<String, NetError>,
    /// How often the socket has opened ([`once_back`]).
    opened: u64,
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
        failed: BTreeMap::new(),
        opened: 0,
        generation: 0,
    });
    cx.set_global(LiveGlobal(hub));
}

/// The hub entity, to `cx.subscribe` to its events.
pub fn hub(cx: &App) -> Entity<LiveHub> {
    cx.global::<LiveGlobal>().0.clone()
}

/// Subscribe to a GET for the view of `cx` while the returned guard lives. `name` is a readable
/// prefix; the id is made unique.
pub fn subscribe<V: 'static>(
    cx: &Context<V>,
    name: &str,
    path: &str,
    query: Query,
) -> Subscription {
    subscribe_for(Some(cx.entity_id()), cx, name, path, query)
}

/// Subscribe to a GET the whole app shares, whatever page is on screen.
pub fn subscribe_shared(cx: &App, name: &str, path: &str, query: Query) -> Subscription {
    subscribe_for(None, cx, name, path, query)
}

fn subscribe_for(
    view: Option<EntityId>,
    cx: &App,
    name: &str,
    path: &str,
    query: Query,
) -> Subscription {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let mut prefix: String = name.chars().take(protocol::MAX_ID_LEN - 21).collect();
    prefix.push('-');
    let id = format!("{prefix}{n}");
    let shared = hub(cx).read(cx).shared.clone();
    {
        let mut s = shared.lock().expect("live state");
        let read = Wanted {
            view,
            path: path.to_string(),
            query,
        };
        if let Some(tx) = &s.commands
            && !s.is_hidden(&read)
        {
            let _ = tx.try_send(read.subscribe(&id));
        }
        s.wanted.insert(id.clone(), read);
    }
    Subscription { id, shared }
}

/// A page kept for Back or Forward goes out of sight, or comes back. Its reads stop meanwhile, so
/// the server answers a write to the page on screen first, and catch up when it is shown again
/// (asked with their last ETags, as after a reconnect).
pub fn set_hidden(view: EntityId, hidden: bool, cx: &App) {
    let Some(g) = cx.try_global::<LiveGlobal>() else {
        return;
    };
    let mut s = g.0.read(cx).shared.lock().expect("live state");
    let changed = if hidden {
        s.hidden.insert(view)
    } else {
        s.hidden.remove(&view)
    };
    let Some(tx) = s.commands.as_ref().filter(|_| changed) else {
        return;
    };
    for (id, read) in s.wanted.iter().filter(|(_, r)| r.view == Some(view)) {
        let _ = tx.try_send(if hidden {
            Command::Pause { id: id.clone() }
        } else {
            read.subscribe(id)
        });
    }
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

/// The socket is open: a new subscription is answered at once, so its first answer can be the read.
pub fn is_open(cx: &App) -> bool {
    status(cx) == Status::Live(State::Open)
}

/// How often the socket has opened: a view notes it as it starts a read that it makes once, over
/// REST, for [`once_back`].
pub fn opened(cx: &App) -> u64 {
    hub(cx).read(cx).opened
}

/// Whether the socket has opened again since [`opened`] was `began`: a read that failed was lost
/// in an outage that is over.
pub fn is_back(began: u64, cx: &App) -> bool {
    is_open(cx) && opened(cx) != began
}

/// Call `again` when the server may be back for a read that could not reach it: as soon as the
/// socket has opened again since `began`, else after the polling interval (a short outage the
/// socket outlived, or a server without one). Dropping the task stops it.
pub fn once_back<V: 'static>(
    cx: &mut Context<V>,
    began: u64,
    again: impl FnOnce(&mut V, &mut Context<V>) + 'static,
) -> Task<()> {
    let (tx, reopened) = async_channel::bounded(1);
    if is_back(began, cx) {
        let _ = tx.try_send(());
    }
    let events = cx.subscribe(&hub(cx), move |_, _, ev: &LiveEvent, cx| {
        if matches!(ev, LiveEvent::StateChanged) && is_back(began, cx) {
            let _ = tx.try_send(());
        }
    });
    let interval = cx.background_executor().timer(protocol::POLL_INTERVAL);
    cx.spawn(async move |this, cx| {
        let reopened = std::pin::pin!(reopened.recv());
        futures::future::select(reopened, interval).await;
        drop(events);
        this.update(cx, again).ok();
    })
}

/// What a view shows for a read it has no answer to: `loading`, or that the server cannot be
/// reached.
pub fn waiting_words(sub: Option<&Subscription>, loading: &str, cx: &App) -> String {
    sub.and_then(|s| {
        hub(cx)
            .read(cx)
            .failed
            .get(s.id())
            .map(notice::read_failure)
    })
    .unwrap_or_else(|| loading.to_string())
}

/// The socket as tests need it: its state, and what views ask of it instead of a driver.
#[cfg(test)]
pub fn stand_in(state: State, cx: &mut App) -> async_channel::Receiver<Command> {
    let (tx, commands) = async_channel::unbounded();
    hub(cx).update(cx, |h, cx| {
        h.shared.lock().expect("live state").commands = Some(tx);
        h.set_status(Status::Live(state), cx);
    });
    commands
}

/// Every subscription views hold: its id and path.
#[cfg(test)]
pub fn wanted(cx: &App) -> Vec<(String, String)> {
    let shared = hub(cx).read(cx).shared.clone();
    let s = shared.lock().expect("live state");
    s.wanted
        .iter()
        .map(|(id, w)| (id.clone(), w.path.clone()))
        .collect()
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
        if status == Status::Live(State::Open) {
            self.opened += 1;
        }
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
            for (id, read) in &s.wanted {
                if !s.is_hidden(read) {
                    let _ = tx.try_send(read.subscribe(id));
                }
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
        self.failed.clear();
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
                self.failed.remove(&answer.id);
                cx.emit(LiveEvent::Answer {
                    id: answer.id,
                    status: answer.status,
                    body: Arc::new(answer.body),
                    first,
                });
            }
            Event::ReadFailed { id, error } => {
                {
                    let shared = self.shared.lock().expect("live state");
                    self.failed.retain(|id, _| shared.wanted.contains_key(id));
                }
                self.failed.insert(id.clone(), error.clone());
                cx.emit(LiveEvent::Failed { id, error });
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
