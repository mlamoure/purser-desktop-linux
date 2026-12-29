//! The subscriptions the app holds, independent of whether a socket is open: what each view
//! reads, the last ETag the socket gave for it, and whether the socket refused it (then it is
//! read over REST). Pure state: the driver feeds it frames and sends what it returns.

use super::protocol::{
    Answer, ClientFrame, DEFAULT_MAX_SUBSCRIPTIONS, MAX_CLIENT_FRAME_BYTES, Query, Refusal,
    ServerFrame, refusal,
};
use std::collections::BTreeMap;

/// How a subscription is read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Via {
    /// Through the socket (while one is open).
    Socket,
    /// Over REST every 30 seconds: the socket refused it (`code`), or it does not fit.
    Rest(String),
}

#[derive(Clone, Debug)]
pub struct Sub {
    pub path: String,
    pub query: Query,
    /// The last ETag the socket sent for this read, sent back on resubscribe.
    pub etag: Option<String>,
    pub via: Via,
    /// The last body seen over REST (polling compares bodies, not ETags).
    pub polled: Option<(u16, Vec<u8>)>,
    /// Not read for now: the page that shows it is kept for Back or Forward, out of sight.
    pub paused: bool,
}

/// What a frame means for the views.
#[derive(Clone, Debug, PartialEq)]
pub enum Note {
    /// A new answer for subscription `id` (`first`: a snapshot).
    Answer { answer: Answer, first: bool },
    /// The app's copy is current (a resubscribe with the last ETag).
    Unchanged { id: String },
    /// The socket refused this read; it is read over REST from now on.
    MovedToRest { id: String, code: String },
}

#[derive(Default)]
pub struct Registry {
    subs: BTreeMap<String, Sub>,
    max: Option<usize>,
}

impl Registry {
    pub fn get(&self, id: &str) -> Option<&Sub> {
        self.subs.get(id)
    }

    pub fn len(&self) -> usize {
        self.subs.len()
    }

    pub fn is_empty(&self) -> bool {
        self.subs.is_empty()
    }

    pub fn ids(&self) -> impl Iterator<Item = &String> {
        self.subs.keys()
    }

    /// The socket's limit from `ready`.
    pub fn set_max(&mut self, max: Option<usize>) {
        self.max = max;
    }

    fn socket_count(&self) -> usize {
        self.subs.values().filter(|s| s.via == Via::Socket).count()
    }

    /// Add or replace a subscription. Returns the frame to send if a socket is open; `None`
    /// when it is read over REST instead (over the socket's limit, or a frame too large).
    pub fn subscribe(&mut self, id: &str, path: &str, query: Query) -> Option<String> {
        let same = self
            .subs
            .get(id)
            .is_some_and(|s| s.path == path && s.query == query);
        if !same {
            self.subs.remove(id);
            let full = self.socket_count() >= self.max.unwrap_or(DEFAULT_MAX_SUBSCRIPTIONS);
            self.subs.insert(
                id.to_string(),
                Sub {
                    path: path.to_string(),
                    query,
                    etag: None,
                    via: if full {
                        Via::Rest("too_many".into())
                    } else {
                        Via::Socket
                    },
                    polled: None,
                    paused: false,
                },
            );
        } else if let Some(sub) = self.subs.get_mut(id) {
            sub.paused = false;
        }
        self.frame_for(id)
    }

    /// Stop reading `id` but keep what the app holds of it: subscribing to the same read again
    /// asks with its last ETag, as after a reconnect.
    pub fn pause(&mut self, id: &str) -> Option<String> {
        let sub = self.subs.get_mut(id)?;
        let reading = !std::mem::replace(&mut sub.paused, true);
        (reading && sub.via == Via::Socket).then(|| ClientFrame::Unsubscribe { id }.to_json())
    }

    pub fn unsubscribe(&mut self, id: &str) -> Option<String> {
        let sub = self.subs.remove(id)?;
        (sub.via == Via::Socket && !sub.paused).then(|| ClientFrame::Unsubscribe { id }.to_json())
    }

    /// The `subscribe` frame for `id`, with its last ETag; a frame over the server's limit moves
    /// the read to REST. None while it is paused.
    fn frame_for(&mut self, id: &str) -> Option<String> {
        let sub = self.subs.get_mut(id)?;
        if sub.via != Via::Socket || sub.paused {
            return None;
        }
        let frame = ClientFrame::Subscribe {
            id,
            path: &sub.path,
            query: &sub.query,
            etag: sub.etag.as_deref(),
        }
        .to_json();
        if frame.len() > MAX_CLIENT_FRAME_BYTES {
            sub.via = Via::Rest("too_large".into());
            return None;
        }
        Some(frame)
    }

    /// Every socket subscription again, with its last ETag: after a reconnect.
    pub fn resubscribe_all(&mut self) -> Vec<String> {
        let ids: Vec<String> = self.subs.keys().cloned().collect();
        ids.iter().filter_map(|id| self.frame_for(id)).collect()
    }

    /// Reads to poll over REST: all of them while the socket is closed, else the refused ones.
    pub fn to_poll(&self, socket_open: bool) -> Vec<(String, String, Query)> {
        self.subs
            .iter()
            .filter(|(_, s)| !s.paused && (!socket_open || s.via != Via::Socket))
            .map(|(id, s)| (id.clone(), s.path.clone(), s.query.clone()))
            .collect()
    }

    /// The reads the app holds nothing for yet: a page waits for their first answer.
    pub fn unanswered(&self) -> Vec<(String, String, Query)> {
        self.to_poll(false)
            .into_iter()
            .filter(|(id, ..)| self.is_unanswered(id))
            .collect()
    }

    pub fn is_unanswered(&self, id: &str) -> bool {
        self.subs
            .get(id)
            .is_some_and(|s| !s.paused && s.etag.is_none() && s.polled.is_none())
    }

    /// A polled answer: a note when the body differs from the last one polled.
    pub fn polled(&mut self, id: &str, status: u16, bytes: Vec<u8>) -> Option<Note> {
        let sub = self.subs.get_mut(id)?;
        // First only when the app holds nothing for this read yet.
        let first = sub.polled.is_none() && sub.etag.is_none();
        if sub
            .polled
            .as_ref()
            .is_some_and(|(s, b)| *s == status && *b == bytes)
        {
            return None;
        }
        let body = serde_json::from_slice(&bytes)
            .unwrap_or_else(|_| serde_json::Value::String(String::from_utf8_lossy(&bytes).into()));
        sub.polled = Some((status, bytes));
        Some(Note::Answer {
            answer: Answer {
                id: id.to_string(),
                etag: String::new(),
                status,
                body,
            },
            first,
        })
    }

    /// Take a server frame. Returns notes for the views and frames to send back.
    pub fn apply(&mut self, frame: &ServerFrame) -> (Vec<Note>, Vec<String>) {
        let mut notes = Vec::new();
        let mut out = Vec::new();
        match frame {
            ServerFrame::Ready {
                max_subscriptions, ..
            } => self.set_max(*max_subscriptions),
            ServerFrame::Snapshot(a) | ServerFrame::Update(a) => {
                // An answer for a subscription already dropped is stale: ignore it.
                if let Some(sub) = self.subs.get_mut(&a.id) {
                    // First only when the app holds nothing for this read yet: a snapshot
                    // after a reconnect is a change (it happened while the socket was down).
                    let first = sub.etag.is_none() && sub.polled.is_none();
                    sub.etag = Some(a.etag.clone());
                    // A socket answer supersedes what polling saw.
                    sub.polled = None;
                    notes.push(Note::Answer {
                        answer: a.clone(),
                        first,
                    });
                }
            }
            ServerFrame::Unchanged { id, etag } => {
                if let Some(sub) = self.subs.get_mut(id) {
                    sub.etag = Some(etag.clone());
                    notes.push(Note::Unchanged { id: id.clone() });
                }
            }
            ServerFrame::Refetch { ids } => {
                for id in ids {
                    out.extend(self.frame_for(id));
                }
            }
            ServerFrame::Error {
                id: Some(id), code, ..
            } => {
                if let Some(sub) = self.subs.get_mut(id) {
                    sub.via = Via::Rest(code.clone());
                    if refusal(code) == Refusal::ReadOverRest || sub.polled.is_none() {
                        notes.push(Note::MovedToRest {
                            id: id.clone(),
                            code: code.clone(),
                        });
                    }
                }
            }
            _ => {}
        }
        (notes, out)
    }

    /// A read moved to REST because the server was briefly `unavailable` goes back to the
    /// socket on the next connection.
    pub fn retry_unavailable(&mut self) {
        for sub in self.subs.values_mut() {
            if sub.via == Via::Rest("unavailable".into()) {
                sub.via = Via::Socket;
            }
        }
    }
}
