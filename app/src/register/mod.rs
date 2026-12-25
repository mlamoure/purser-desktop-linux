//! The account page and its register (issue #7), the UI-free part: the server's reads
//! ([`wire`]), the views and filters ([`views`]), the rows read a page at a time as they come
//! into view ([`window`]), what each row shows and offers ([`rows`]), the category picker's
//! options ([`category`]), the forms ([`forms`]), the page's layout choices ([`layout`]), the
//! page's words ([`words`]) and a synthetic stand-in for the server ([`synthetic`]). The view
//! is `pages/account`.
//!
//! The page talks to the server through [`Backend`]: the signed-in grant or the synthetic
//! stand-in, answering the same requests, so the page has one code path and the in-process
//! walkthroughs exercise it.

pub mod category;
pub mod correction;
pub mod forms;
pub mod layout;
pub mod locate;
pub mod order;
pub mod recorded;
pub mod rows;
pub mod synthetic;
pub mod views;
pub mod window;
pub mod wire;
pub mod words;

use crate::bills::Failure;
use crate::grant::Grant;
use serde_json::Value;
use std::sync::{Arc, Mutex};

/// Where the page's requests go.
#[derive(Clone)]
pub enum Backend {
    Server(Arc<Grant>),
    Synthetic(Arc<Mutex<synthetic::Synthetic>>),
}

impl Backend {
    /// One request; the answer's JSON body (`null` when empty).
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
                    .map_err(|(status, detail)| {
                        Failure::from_net(crate::net::NetError::Status(status, detail))
                    })
            }
            Backend::Server(grant) => {
                crate::bills::Backend::Server(grant)
                    .send(method, path, body)
                    .await
            }
        }
    }

    pub fn is_synthetic(&self) -> bool {
        matches!(self, Backend::Synthetic(_))
    }
}
