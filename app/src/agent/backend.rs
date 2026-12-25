//! Where the integration's reads and writes go: the person's Purser server over HTTPS
//! ([`HttpBackend`]), or the in-memory [`super::fake::FakeServer`] (synthetic data and tests).
//!
//! Both speak the server's REST routes and JSON bodies, so everything above this seam (the
//! store, the polling fallback, the live client) is exercised the same way in tests as against
//! a real server.

use crate::grant::Grant;
use serde_json::Value;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

pub type Fut<T> = Pin<Box<dyn Future<Output = anyhow::Result<T>> + Send>>;

/// A server the app talks to. Paths are exactly the REST routes (`/agent-requests/summary`).
pub trait Backend: Send + Sync + 'static {
    fn get(&self, path: &str) -> Fut<Value>;
    fn post(&self, path: &str, body: Option<Value>) -> Fut<Value>;
    /// A settings write (`PUT /config`: the connect steps' Hide agent tools).
    fn put(&self, path: &str, body: Option<Value>) -> Fut<Value>;
}

pub type SharedBackend = Arc<dyn Backend>;

/// The person's own server, through the signed-in device's grant (its access token is
/// refreshed on 401, DESIGN.md §3).
pub struct HttpBackend {
    pub grant: Arc<Grant>,
}

impl HttpBackend {
    fn send(&self, method: reqwest::Method, path: &str, body: Option<Value>) -> Fut<Value> {
        let grant = self.grant.clone();
        let path = path.to_string();
        // Runs on the network runtime; the caller awaits a runtime-neutral channel.
        let rx =
            crate::net::spawn(async move { grant.send_json(method, &path, body.as_ref()).await });
        Box::pin(async move {
            rx.recv()
                .await
                .map_err(anyhow::Error::from)?
                .map_err(anyhow::Error::from)
        })
    }
}

impl Backend for HttpBackend {
    fn get(&self, path: &str) -> Fut<Value> {
        self.send(reqwest::Method::GET, path, None)
    }

    fn post(&self, path: &str, body: Option<Value>) -> Fut<Value> {
        self.send(reqwest::Method::POST, path, body)
    }

    fn put(&self, path: &str, body: Option<Value>) -> Fut<Value> {
        self.send(reqwest::Method::PUT, path, body)
    }
}
