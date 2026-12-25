//! Needs attention (issue #10): everything Purser asks the person to look at, by type and
//! level, with every decision the web page offers.
//!
//! - [`wire`]: the server's reads and answers.
//! - [`words`]: every sentence the page says (the web app's words).
//! - [`model`]: the page's state, the cards it draws and what each action does, without a
//!   window ([`model::Model`]); `pages/attention.rs` is the GPUI view over it.
//! - [`synthetic`]: an in-memory stand-in for the attention API, for `PURSER_SYNTHETIC=1` and
//!   the in-process walkthroughs.
//! - [`Backend`]: where reads and writes go: the person's server through the grant, or the
//!   stand-in.

pub mod model;
pub mod synthetic;
pub mod wire;
pub mod words;

use crate::grant::Grant;
use crate::net::NetError;
use serde_json::Value;
use std::sync::{Arc, Mutex};

/// A refused read, with the server's words when it gave any.
fn refused(status: u16, body: &Value) -> NetError {
    NetError::Status(status, crate::net::error_detail(body).unwrap_or_default())
}

/// Where Needs attention's reads and writes go.
#[derive(Clone)]
pub enum Backend {
    Server(Arc<Grant>),
    Synthetic(Arc<Mutex<synthetic::Fake>>),
}

/// `path?query`, encoded.
pub fn path_with_query(path: &str, query: &[(String, String)]) -> String {
    if query.is_empty() {
        return path.to_string();
    }
    let q: String = url::form_urlencoded::Serializer::new(String::new())
        .extend_pairs(query)
        .finish();
    format!("{path}?{q}")
}

impl Backend {
    /// Run one of this backend's requests and hand its answer to an async caller (GPUI). The
    /// server's come from the network runtime; the synthetic stand-in answers at once, so an
    /// in-process test never races a thread.
    pub fn run<T: Send + 'static>(
        &self,
        request: impl std::future::Future<Output = T> + Send + 'static,
    ) -> async_channel::Receiver<T> {
        match self {
            Backend::Server(_) => crate::net::spawn(request),
            Backend::Synthetic(_) => {
                let (tx, rx) = async_channel::bounded(1);
                let _ = tx.try_send(futures::executor::block_on(request));
                rx
            }
        }
    }

    /// A read: its body, or why it failed. A read sent with a body (the link preview) is a
    /// `POST` that changes nothing.
    pub async fn read(
        &self,
        path: String,
        query: Vec<(String, String)>,
        body: Option<Value>,
    ) -> Result<Value, NetError> {
        match self {
            Backend::Server(grant) => {
                let full = path_with_query(&path, &query);
                match body {
                    None => grant.get_json::<Value>(&full).await,
                    Some(b) => match grant
                        .send_json_status(reqwest::Method::POST, &full, Some(&b))
                        .await?
                    {
                        (s, v) if (200..300).contains(&s) => Ok(v),
                        (s, v) => Err(refused(s, &v)),
                    },
                }
            }
            Backend::Synthetic(fake) => {
                let (status, v) =
                    fake.lock()
                        .expect("synthetic attention")
                        .get(&path, &query, body.as_ref());
                if (200..300).contains(&status) {
                    Ok(v)
                } else {
                    Err(refused(status, &v))
                }
            }
        }
    }

    /// A write: the status and body whatever the status, or why there was no answer.
    pub async fn write(
        &self,
        method: &'static str,
        path: String,
        body: Option<Value>,
    ) -> Result<(u16, Value), NetError> {
        match self {
            Backend::Server(grant) => {
                let m = reqwest::Method::from_bytes(method.as_bytes())
                    .map_err(|e| NetError::Other(e.to_string()))?;
                grant.send_json_status(m, &path, body.as_ref()).await
            }
            Backend::Synthetic(fake) => {
                Ok(fake
                    .lock()
                    .expect("synthetic attention")
                    .send(method, &path, body.as_ref()))
            }
        }
    }
}
