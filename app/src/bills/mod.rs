//! Bills & income (issue #11), the UI-free part: the server's schedule reads ([`api`]), the
//! cadence words and rules ([`cadence`]), the table's rows and words ([`rows`]), the schedule
//! form ([`form`]), a synthetic stand-in for the server ([`synthetic`]), and what glows when a
//! live update changes a row ([`glow`]). The view is `pages/bills`.
//!
//! The page talks to the server through [`Backend`]: the signed-in grant, or the synthetic
//! stand-in, answering the same requests (method, path, JSON body), so the page has one code
//! path and the in-process walkthroughs exercise it.

pub mod api;
pub mod cadence;
pub mod dates;
pub mod form;
pub mod glow;
pub mod rows;
pub mod synthetic;

use crate::grant::Grant;
use crate::net::NetError;
use serde_json::Value;
use std::sync::{Arc, Mutex};

/// Where the page's requests go.
#[derive(Clone)]
pub enum Backend {
    Server(Arc<Grant>),
    Synthetic(Arc<Mutex<synthetic::Synthetic>>),
}

/// A failed request: the words to show, and the network error when there was one (a revoked
/// grant or a changed server identity is the app's to handle).
#[derive(Clone, Debug)]
pub struct Failure {
    pub words: String,
    pub net: Option<Arc<NetError>>,
}

impl Failure {
    fn from_net(e: NetError) -> Self {
        let words = match &e {
            NetError::Status(_, detail) if !detail.is_empty() => detail.clone(),
            other => other.to_string(),
        };
        Failure {
            words,
            net: Some(Arc::new(e)),
        }
    }
}

impl Backend {
    /// Send one request; the answer's JSON body (`null` when empty).
    pub async fn send(
        self,
        method: &'static str,
        path: String,
        body: Option<Value>,
    ) -> Result<Value, Failure> {
        match self {
            Backend::Synthetic(s) => {
                let mut s = s.lock().map_err(|_| Failure {
                    words: "synthetic data unavailable".into(),
                    net: None,
                })?;
                s.handle(method, &path, body.as_ref())
                    .map_err(|(_, detail)| Failure {
                        words: detail,
                        net: None,
                    })
            }
            Backend::Server(grant) => {
                let m = reqwest::Method::from_bytes(method.as_bytes()).map_err(|e| Failure {
                    words: e.to_string(),
                    net: None,
                })?;
                grant
                    .send_json(m, &path, body.as_ref())
                    .await
                    .map_err(Failure::from_net)
            }
        }
    }
}

/// A path with a query, each value percent-encoded.
pub fn with_query(path: &str, pairs: &[(&str, &str)]) -> String {
    if pairs.is_empty() {
        return path.to_string();
    }
    let q: String = url::form_urlencoded::Serializer::new(String::new())
        .extend_pairs(pairs)
        .finish();
    format!("{path}?{q}")
}
