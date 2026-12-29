//! Reads that stay current: the one way a view asks for a REST read and hears when it changes
//! (DESIGN.md §4).
//!
//! A view calls [`watch`] with exactly a GET path from `openapi.json` (`/agent-requests/summary`)
//! and a callback; it gets the body now and again whenever it changes, until it drops the
//! [`Watch`]. Where the bodies come from is the installed [`ReadSource`]:
//!
//! - signed in, [`LiveReads`] subscribes through the live client (issue #5, `live::subscribe`):
//!   the `/live` socket's `snapshot` / `update` bodies, and the client's own 30-second REST
//!   polling for what the socket refuses or while it cannot open;
//! - over the in-memory fake server (synthetic data, tests), [`Polling`] re-reads every watched
//!   path every 30 seconds.
//!
//! After the person's own write, a view calls [`refresh`] for the reads that write affects, so
//! the result shows at once whichever source is installed. Views that watch also observe the
//! [`Reads`] global and watch again when the source is replaced (see `agent::store`).

use crate::agent::backend::SharedBackend;
use crate::net::NetError;
use gpui::{App, AsyncApp, Global};
use serde_json::Value;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::time::Duration;

/// The polling fallback's interval (server design: the UI polls every 30 seconds).
pub const POLL_EVERY: Duration = Duration::from_secs(30);

/// A body, or why the read failed (with the server's refusal, whichever way it came).
pub type Body = Result<Value, NetError>;
pub type OnBody = Rc<dyn Fn(Body, &mut App)>;

/// The refusal behind a [`crate::agent::backend::Backend`]'s error.
pub fn net_error(e: anyhow::Error) -> NetError {
    e.downcast::<NetError>()
        .unwrap_or_else(|e| NetError::Other(format!("{e:#}")))
}

/// A `/live` answer (the socket's, or the live client's own polling) as a [`Body`].
fn live_body(status: u16, body: &Value) -> Body {
    if (200..300).contains(&status) {
        Ok(body.clone())
    } else {
        Err(NetError::Status(
            status,
            crate::net::error_detail(body).unwrap_or_default(),
        ))
    }
}

/// Where watched reads come from. Implemented by [`Polling`] here and by the live client (#5).
pub trait ReadSource {
    /// Start delivering `path`'s body: now, and whenever it changes. Returns the watch's id.
    fn watch(&self, path: &str, on_body: OnBody, cx: &mut App) -> u64;
    /// Stop delivering (the [`Watch`] was dropped). No `App` here: drop has none, so a source
    /// queues what it must send (an `unsubscribe` frame) for its next turn.
    fn unwatch(&self, id: u64);
    /// Read `path` again now for every watch of it (after the person's own write).
    fn refresh(&self, path: &str, cx: &mut App);
    /// True for a live socket; false while polling.
    fn is_live(&self) -> bool;
}

/// The installed source (an app-wide global).
#[derive(Clone)]
pub struct Reads(pub Rc<dyn ReadSource>);

impl Global for Reads {}

/// Install a source (the live client calls this when its socket opens, and installs polling
/// again when the socket is refused). Views watching through the old one watch again.
pub fn set_source(source: Rc<dyn ReadSource>, cx: &mut App) {
    cx.set_global(Reads(source));
}

/// Install [`Polling`] over `backend` unless a source is already installed.
pub fn ensure_polling(backend: SharedBackend, cx: &mut App) {
    if !cx.has_global::<Reads>() {
        set_source(Rc::new(Polling::new(backend)), cx);
    }
}

/// Replace the source with [`Polling`] over `backend` (sign-in to another server, sign-out).
pub fn reset_polling(backend: SharedBackend, cx: &mut App) {
    set_source(Rc::new(Polling::new(backend)), cx);
}

/// A watch; dropping it stops the deliveries.
pub struct Watch {
    id: u64,
    source: Rc<dyn ReadSource>,
}

impl Drop for Watch {
    fn drop(&mut self) {
        self.source.unwatch(self.id);
    }
}

/// Watch `path` through the installed source; `None` before any source exists (signed out).
pub fn watch(path: &str, on_body: OnBody, cx: &mut App) -> Option<Watch> {
    let source = cx.try_global::<Reads>()?.0.clone();
    let id = source.watch(path, on_body, cx);
    Some(Watch { id, source })
}

/// Read `path` again now, for every watch of it.
pub fn refresh(path: &str, cx: &mut App) {
    if let Some(source) = cx.try_global::<Reads>().map(|r| r.0.clone()) {
        source.refresh(path, cx);
    }
}

pub fn is_live(cx: &App) -> bool {
    cx.try_global::<Reads>().is_some_and(|r| r.0.is_live())
}

// ---- the polling fallback ------------------------------------------------------------------------

#[derive(Default)]
struct PollState {
    watches: BTreeMap<u64, (String, OnBody)>,
    next: u64,
    ticking: bool,
}

/// Re-reads every watched path every [`POLL_EVERY`].
pub struct Polling {
    backend: SharedBackend,
    state: Rc<RefCell<PollState>>,
}

impl Polling {
    pub fn new(backend: SharedBackend) -> Self {
        Polling {
            backend,
            state: Rc::default(),
        }
    }

    fn fetch(&self, ids: Vec<u64>, cx: &mut App) {
        let state = self.state.clone();
        for id in ids {
            let Some(path) = state.borrow().watches.get(&id).map(|w| w.0.clone()) else {
                continue;
            };
            let fut = self.backend.get(&path);
            let state = state.clone();
            cx.spawn(async move |cx: &mut AsyncApp| {
                let body = fut.await.map_err(net_error);
                // The watch may have gone while the read was in flight.
                let cb = state.borrow().watches.get(&id).map(|w| w.1.clone());
                if let Some(cb) = cb {
                    cx.update(|cx| cb(body, cx));
                }
            })
            .detach();
        }
    }

    fn tick(&self, cx: &mut App) {
        if self.state.borrow().ticking {
            return;
        }
        self.state.borrow_mut().ticking = true;
        let state = self.state.clone();
        let backend = self.backend.clone();
        cx.spawn(async move |cx: &mut AsyncApp| {
            loop {
                cx.background_executor().timer(POLL_EVERY).await;
                let ids: Vec<u64> = state.borrow().watches.keys().copied().collect();
                if ids.is_empty() {
                    state.borrow_mut().ticking = false;
                    return;
                }
                let poll = Polling {
                    backend: backend.clone(),
                    state: state.clone(),
                };
                cx.update(|cx| poll.fetch(ids, cx));
            }
        })
        .detach();
    }
}

impl ReadSource for Polling {
    fn watch(&self, path: &str, on_body: OnBody, cx: &mut App) -> u64 {
        let id = {
            let mut s = self.state.borrow_mut();
            s.next += 1;
            let id = s.next;
            s.watches.insert(id, (path.to_string(), on_body));
            id
        };
        self.fetch(vec![id], cx);
        self.tick(cx);
        id
    }

    fn unwatch(&self, id: u64) {
        self.state.borrow_mut().watches.remove(&id);
    }

    fn refresh(&self, path: &str, cx: &mut App) {
        let ids: Vec<u64> = self
            .state
            .borrow()
            .watches
            .iter()
            .filter(|(_, (p, _))| p == path)
            .map(|(id, _)| *id)
            .collect();
        self.fetch(ids, cx);
    }

    fn is_live(&self) -> bool {
        false
    }
}

// ---- the live client ----------------------------------------------------------------------------

struct LiveWatch {
    path: String,
    on_body: OnBody,
    _sub: crate::live::Subscription,
}

#[derive(Default)]
struct LiveState {
    watches: BTreeMap<u64, LiveWatch>,
    next: u64,
}

/// Reads through the live client (#5): each watch is a `/live` subscription whose answers come
/// back as `LiveEvent::Answer`. The client itself reads over REST every 30 seconds what the socket
/// refuses or while it cannot open. [`ReadSource::refresh`] (after the person's own write) reads
/// over REST at once, because a subscription answers only when the server says it changed.
pub struct LiveReads {
    backend: SharedBackend,
    state: Rc<RefCell<LiveState>>,
    _events: gpui::Subscription,
}

impl LiveReads {
    pub fn new(backend: SharedBackend, cx: &mut App) -> Self {
        let state: Rc<RefCell<LiveState>> = Rc::default();
        let s = state.clone();
        let events = cx.subscribe(
            &crate::live::hub(cx),
            move |_, ev: &crate::live::LiveEvent, cx| {
                let (id, body) = match ev {
                    crate::live::LiveEvent::Answer {
                        id, status, body, ..
                    } => (id, live_body(*status, body)),
                    crate::live::LiveEvent::Failed { id, error } => (id, Err(error.clone())),
                    _ => return,
                };
                let cb = s
                    .borrow()
                    .watches
                    .values()
                    .find(|w| w._sub.id() == id)
                    .map(|w| w.on_body.clone());
                if let Some(cb) = cb {
                    cb(body, cx);
                }
            },
        );
        LiveReads {
            backend,
            state,
            _events: events,
        }
    }
}

/// Split `/agent-requests?limit=30&before=…` into the path and the live client's query.
pub fn split(path_and_query: &str) -> (String, crate::live::protocol::Query) {
    let (path, q) = path_and_query
        .split_once('?')
        .unwrap_or((path_and_query, ""));
    let pairs: Vec<(String, String)> = url::form_urlencoded::parse(q.as_bytes())
        .into_owned()
        .collect();
    let refs: Vec<(&str, &str)> = pairs
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    (path.to_string(), crate::live::protocol::query(&refs))
}

impl ReadSource for LiveReads {
    fn watch(&self, path: &str, on_body: OnBody, cx: &mut App) -> u64 {
        let (p, query) = split(path);
        let sub = crate::live::subscribe_shared(cx, "agent", &p, query);
        let mut s = self.state.borrow_mut();
        s.next += 1;
        let id = s.next;
        s.watches.insert(
            id,
            LiveWatch {
                path: path.to_string(),
                on_body,
                _sub: sub,
            },
        );
        id
    }

    fn unwatch(&self, id: u64) {
        self.state.borrow_mut().watches.remove(&id);
    }

    fn refresh(&self, path: &str, cx: &mut App) {
        let cbs: Vec<OnBody> = self
            .state
            .borrow()
            .watches
            .values()
            .filter(|w| w.path == path)
            .map(|w| w.on_body.clone())
            .collect();
        if cbs.is_empty() {
            return;
        }
        let fut = self.backend.get(path);
        cx.spawn(async move |cx: &mut AsyncApp| {
            let body = fut.await.map_err(net_error);
            cx.update(|cx| {
                for cb in cbs {
                    cb(body.clone(), cx);
                }
            });
        })
        .detach();
    }

    fn is_live(&self) -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kit::notice::must_sign_in_again;
    use serde_json::json;

    /// The refusal reads the same over the socket and over REST.
    #[test]
    fn a_refusal_keeps_its_code_whichever_way_it_came() {
        let answer = json!({"detail": {"code": "browser_sign_in_required", "message": "no"}});
        let live = live_body(403, &answer).unwrap_err();
        let rest = NetError::Status(403, answer["detail"].to_string());
        assert_eq!(live, net_error(rest.into()));
        assert!(must_sign_in_again(&live));
        assert_eq!(live_body(200, &answer), Ok(answer));
    }
}
