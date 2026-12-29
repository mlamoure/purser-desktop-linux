//! The `/live` wire protocol (server #1331, `docs/reference/live.md`), as plain types: the
//! frames the app sends and receives, what a close code means for the app, and the retry
//! delays. No I/O here; [`super::driver`] does the talking.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::time::Duration;

/// The protocol version this client speaks (`ready.protocol`).
pub const PROTOCOL: u32 = 1;
/// The server's limit on one frame the app sends (one GET's path and query).
pub const MAX_CLIENT_FRAME_BYTES: usize = 16 * 1024;
/// The subscriptions one socket may hold when `ready` does not say.
pub const DEFAULT_MAX_SUBSCRIPTIONS: usize = 200;
/// `auth` frames closer together than this are refused (`auth_too_soon`).
pub const AUTH_INTERVAL: Duration = Duration::from_secs(2);
/// After `auth_required`, the server closes with 4401 unless a fresh token arrives within this.
pub const REAUTH_WINDOW: Duration = Duration::from_secs(30);
/// The first `auth` frame must arrive within five seconds; `ready` should follow well inside this.
pub const READY_TIMEOUT: Duration = Duration::from_secs(10);
/// The server is asked for a sign of life (a WebSocket ping) once nothing has arrived for this
/// long: the interval of the server's agent socket. Purser itself pings every 20 seconds, so a
/// healthy socket is rarely this quiet.
pub const PING_AFTER: Duration = Duration::from_secs(30);
/// How long the server may take to show that sign, or to take a frame the app sends.
pub const ANSWER_WITHIN: Duration = Duration::from_secs(10);
/// Polling fallback period (DESIGN.md §4), and the period for reads refused by the socket.
pub const POLL_INTERVAL: Duration = Duration::from_secs(30);
/// An `id` is at most 64 characters.
pub const MAX_ID_LEN: usize = 64;

/// A query parameter's value: one, or a list for a parameter that repeats.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum QueryValue {
    One(String),
    Many(Vec<String>),
}

/// A GET's query as an object of parameters, as the `subscribe` frame takes it.
pub type Query = BTreeMap<String, QueryValue>;

/// Build a [`Query`] from pairs; a name that repeats becomes a list, in order.
pub fn query(pairs: &[(&str, &str)]) -> Query {
    let mut q = Query::new();
    for (k, v) in pairs {
        match q.remove(*k) {
            None => q.insert(k.to_string(), QueryValue::One(v.to_string())),
            Some(QueryValue::One(first)) => {
                q.insert(k.to_string(), QueryValue::Many(vec![first, v.to_string()]))
            }
            Some(QueryValue::Many(mut all)) => {
                all.push(v.to_string());
                q.insert(k.to_string(), QueryValue::Many(all))
            }
        };
    }
    q
}

/// The query as `name=value` pairs in a stable order, for reading the same GET over REST.
pub fn query_pairs(q: &Query) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for (k, v) in q {
        match v {
            QueryValue::One(s) => out.push((k.clone(), s.clone())),
            QueryValue::Many(all) => out.extend(all.iter().map(|s| (k.clone(), s.clone()))),
        }
    }
    out
}

/// What the app sends.
#[derive(Debug, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ClientFrame<'a> {
    Auth {
        token: &'a str,
    },
    Subscribe {
        id: &'a str,
        path: &'a str,
        query: &'a Query,
        #[serde(skip_serializing_if = "Option::is_none")]
        etag: Option<&'a str>,
    },
    Unsubscribe {
        id: &'a str,
    },
}

impl ClientFrame<'_> {
    pub fn to_json(&self) -> String {
        serde_json::to_string(self).expect("client frames always serialize")
    }
}

/// A subscription's answer: what the REST GET returns, an error status included.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Answer {
    pub id: String,
    pub etag: String,
    pub status: u16,
    pub body: serde_json::Value,
}

/// One entity a write touched (`changed.entities`).
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Entity {
    #[serde(rename = "type")]
    pub kind: String,
    pub id: String,
}

/// The row notice of server decision 285: which rows a write changed, ids only.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct Changed {
    #[serde(default)]
    pub entities: Vec<Entity>,
    /// Too many rows to name (a bulk write): refresh without glowing.
    #[serde(default)]
    pub bulk: bool,
    #[serde(default)]
    pub token_id: Option<String>,
    /// Agent requests the writing token held a claim on: the rows carry the agent's name.
    #[serde(default)]
    pub request_ids: Vec<String>,
}

impl Changed {
    pub fn by_agent(&self) -> bool {
        !self.request_ids.is_empty()
    }

    /// The transaction ids named, for the register.
    pub fn transaction_ids(&self) -> impl Iterator<Item = &str> {
        self.entities
            .iter()
            .filter(|e| e.kind == "transaction")
            .map(|e| e.id.as_str())
    }
}

/// What the server sends.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ServerFrame {
    Ready {
        #[serde(default)]
        protocol: Option<u32>,
        #[serde(default)]
        max_subscriptions: Option<usize>,
        #[serde(default)]
        expires_at: Option<String>,
    },
    Snapshot(Answer),
    Update(Answer),
    Unchanged {
        id: String,
        etag: String,
    },
    Refetch {
        ids: Vec<String>,
    },
    Error {
        #[serde(default)]
        id: Option<String>,
        code: String,
        #[serde(default)]
        detail: Option<String>,
    },
    AuthRequired,
    Changed(Changed),
    /// A frame type this client does not know (a newer server): ignored.
    #[serde(other)]
    Unknown,
}

impl ServerFrame {
    pub fn parse(text: &str) -> Option<Self> {
        serde_json::from_str(text).ok()
    }
}

/// What a subscription `error` code means for the app.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// `not_live`, `not_found`, `bad_request`, `too_large`, `too_many`: read it over REST.
    ReadOverRest,
    /// `unavailable`: the read failed on the server; ask again later (over REST meanwhile).
    TryLater,
}

pub fn refusal(code: &str) -> Refusal {
    match code {
        "unavailable" => Refusal::TryLater,
        _ => Refusal::ReadOverRest,
    }
}

/// What the app does after the socket closes with `code` (`None`: closed without a code, or
/// the connection dropped).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AfterClose {
    /// 4401: the token expired or was revoked. Refresh once; if that fails, sign in again
    /// (DESIGN.md §3.4).
    Unauthorized,
    /// 4429: a newer socket of the same token took this one's place. Wait long (30 s doubling
    /// to 5 min), polling meanwhile, so two copies do not evict each other in a loop.
    Evicted,
    /// 1008 (policy) or 1009 (too big): the server rejected a frame this client sent. A bug in
    /// the client, not the network: retry slowly.
    Rejected,
    /// Anything else (1000, 1001, 1006, 1011, 1012 restart, 1013 try again later): reconnect
    /// with backoff and resubscribe with the last ETags.
    Reconnect,
}

pub fn after_close(code: Option<u16>) -> AfterClose {
    match code {
        Some(4401) | Some(4403) => AfterClose::Unauthorized,
        Some(4429) => AfterClose::Evicted,
        Some(1008) | Some(1009) => AfterClose::Rejected,
        _ => AfterClose::Reconnect,
    }
}

/// Doubling retry delays, as the web app's: 1 s to 30 s for a dropped socket, 30 s to 5 min
/// after eviction.
#[derive(Clone, Debug)]
pub struct Backoff {
    min: Duration,
    max: Duration,
    next: Duration,
}

impl Backoff {
    pub fn new(min: Duration, max: Duration) -> Self {
        Backoff {
            min,
            max,
            next: min,
        }
    }

    pub fn reconnect() -> Self {
        Backoff::new(Duration::from_secs(1), Duration::from_secs(30))
    }

    pub fn evicted() -> Self {
        Backoff::new(Duration::from_secs(30), Duration::from_secs(5 * 60))
    }

    /// The delay to wait now; the next one doubles, up to the cap.
    pub fn next_delay(&mut self) -> Duration {
        let d = self.next;
        self.next = (self.next * 2).min(self.max);
        d
    }

    pub fn reset(&mut self) {
        self.next = self.min;
    }
}

/// The socket's address for a server base URL: `https` becomes `wss`, the path is `/live`.
/// Plain `http` is refused (DESIGN.md §3, L12).
pub fn socket_url(base: &url::Url) -> Option<url::Url> {
    if base.scheme() != "https" {
        return None;
    }
    let mut u = base.join("/live").ok()?;
    u.set_scheme("wss").ok()?;
    u.set_query(None);
    u.set_fragment(None);
    Some(u)
}
