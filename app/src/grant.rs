//! A signed-in device: this app's OAuth grant on one server (DESIGN.md §3; server #1330).
//!
//! - The **access token** (15 minutes) lives in memory only. The **refresh token** rotates on
//!   every use and lives in the keyring ([`crate::secrets`]), stored per server address.
//! - **One refresh at a time.** Rotation has no grace window: a refresh token presented twice
//!   revokes the grant. Every request reads the token under one lock, and a refresh holds that
//!   lock, so requests queue while it runs and nobody can present a spent token.
//! - **401 → refresh once → retry once.** The old access token dies the instant a refresh
//!   commits, so a request that raced a refresh gets 401; it refreshes only if no one else has
//!   since it read its token (the generation tells), then retries with the new one.
//! - **The `/live` socket re-authenticates after each refresh**: [`Grant::watch`] gives the
//!   socket (#5) every new [`Credential`]; it sends `{"type": "auth", "token": …}` on its socket
//!   (the server sends `auth_required` and waits 30 seconds). A socket closed with 4401 calls
//!   [`Grant::unauthorized`] with the generation it used, as a REST 401 does.
//! - **Revoked** (`invalid_grant` from the token endpoint): the grant is over; the refresh token
//!   is deleted, every waiting request fails with [`NetError::InvalidGrant`], and the watch
//!   says [`Credential::SignedOut`]. The app returns to the sign-in step with the server kept.

use crate::data::{ApiTransaction, Row};
use crate::model::ApiAccount;
use crate::net::{Metadata, NetError, NetResult, Server, Tokens};
use crate::secrets::SecretStore;
use serde::Deserialize;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::{Mutex, watch};

/// Refresh this long before the access token expires, so a request does not race the expiry.
pub const REFRESH_MARGIN: Duration = Duration::from_secs(60);

/// What the `/live` socket authenticates with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Credential {
    /// No access token yet (before the first refresh after a restart).
    Pending,
    /// The current access token, its generation (one more per refresh) and how many seconds
    /// it lasts from when it was sent.
    Access {
        token: String,
        generation: u64,
        expires_in: u64,
    },
    /// The grant is revoked or expired: sign in again.
    SignedOut,
}

/// What a token change looked like, for the app's report.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Persisted {
    Keyring,
    MemoryOnly,
    Failed(String),
}

struct State {
    access: Option<(String, Instant)>,
    refresh: String,
    generation: u64,
    signed_out: Option<String>,
}

pub struct Grant {
    pub server: Server,
    pub meta: Metadata,
    store: Arc<dyn SecretStore>,
    state: Mutex<State>,
    tx: watch::Sender<Credential>,
    refreshes: std::sync::atomic::AtomicU64,
}

impl Grant {
    /// A grant from the code exchange: the tokens are stored before anything uses them.
    pub async fn from_exchange(
        server: Server,
        meta: Metadata,
        store: Arc<dyn SecretStore>,
        tokens: Tokens,
    ) -> (Arc<Self>, Persisted) {
        let persisted = persist(&*store, server.base.as_str(), &tokens.refresh_token).await;
        let credential = Credential::Access {
            token: tokens.access_token.clone(),
            generation: 1,
            expires_in: tokens.expires_in,
        };
        let state = State {
            access: Some((
                tokens.access_token,
                Instant::now() + Duration::from_secs(tokens.expires_in),
            )),
            refresh: tokens.refresh_token,
            generation: 1,
            signed_out: None,
        };
        (
            Self::build(server, meta, store, state, credential),
            persisted,
        )
    }

    /// A grant from a stored refresh token (a restart): the first request refreshes.
    pub fn resume(
        server: Server,
        meta: Metadata,
        store: Arc<dyn SecretStore>,
        refresh_token: String,
    ) -> Arc<Self> {
        let state = State {
            access: None,
            refresh: refresh_token,
            generation: 0,
            signed_out: None,
        };
        Self::build(server, meta, store, state, Credential::Pending)
    }

    fn build(
        server: Server,
        meta: Metadata,
        store: Arc<dyn SecretStore>,
        state: State,
        credential: Credential,
    ) -> Arc<Self> {
        let (tx, _) = watch::channel(credential);
        Arc::new(Grant {
            server,
            meta,
            store,
            state: Mutex::new(state),
            tx,
            refreshes: Default::default(),
        })
    }

    /// Every credential change, for the `/live` socket.
    pub fn watch(&self) -> watch::Receiver<Credential> {
        self.tx.subscribe()
    }

    /// How many refreshes this grant has made (the tests and the app's report).
    pub fn refresh_count(&self) -> u64 {
        self.refreshes.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// A usable access token and its generation, refreshing first when it is missing or about
    /// to expire. Waits while another refresh runs.
    pub async fn access(&self) -> NetResult<(String, u64)> {
        let mut s = self.state.lock().await;
        if let Some(why) = &s.signed_out {
            return Err(NetError::InvalidGrant(why.clone()));
        }
        let fresh = s
            .access
            .as_ref()
            .is_some_and(|(_, exp)| Instant::now() + REFRESH_MARGIN < *exp);
        if !fresh {
            self.refresh_locked(&mut s).await?;
        }
        let (token, _) = s.access.clone().expect("refreshed");
        Ok((token, s.generation))
    }

    /// The server refused the token of generation `generation` (REST 401, or the `/live` socket
    /// closed with 4401): refresh unless someone already has, and return the token to retry
    /// with.
    pub async fn unauthorized(&self, generation: u64) -> NetResult<(String, u64)> {
        let mut s = self.state.lock().await;
        if let Some(why) = &s.signed_out {
            return Err(NetError::InvalidGrant(why.clone()));
        }
        if s.generation == generation || s.access.is_none() {
            self.refresh_locked(&mut s).await?;
        }
        let (token, _) = s.access.clone().expect("refreshed");
        Ok((token, s.generation))
    }

    /// Refresh, holding the lock. The new refresh token is stored before the lock is released,
    /// so a restart never finds a spent one.
    async fn refresh_locked(&self, s: &mut State) -> NetResult<()> {
        self.refreshes
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        match self.server.refresh(&self.meta, &s.refresh).await {
            Ok(tokens) => {
                let persisted = persist(
                    &*self.store,
                    self.server.base.as_str(),
                    &tokens.refresh_token,
                )
                .await;
                if let Persisted::Failed(e) = &persisted {
                    log::warn!("the new sign-in could not be stored in the keyring: {e}");
                }
                s.refresh = tokens.refresh_token;
                s.generation += 1;
                s.access = Some((
                    tokens.access_token.clone(),
                    Instant::now() + Duration::from_secs(tokens.expires_in),
                ));
                self.tx.send_replace(Credential::Access {
                    token: tokens.access_token,
                    generation: s.generation,
                    expires_in: tokens.expires_in,
                });
                Ok(())
            }
            Err(NetError::InvalidGrant(why)) => {
                s.signed_out = Some(why.clone());
                s.access = None;
                if let Err(e) = self.store.delete(self.server.base.as_str()).await {
                    log::warn!("could not delete the spent sign-in from the keyring: {e}");
                }
                self.tx.send_replace(Credential::SignedOut);
                Err(NetError::InvalidGrant(why))
            }
            // A lost answer leaves the token as it was. If the server did rotate, the next try
            // presents the spent token and the server signs the device out: the server design
            // has no grace window, so there is nothing safer to do.
            Err(e) => Err(e),
        }
    }

    /// Whether the server has ended this grant.
    pub async fn is_signed_out(&self) -> bool {
        self.state.lock().await.signed_out.is_some()
    }

    /// Sign out: revoke the grant at the server (best effort) and delete the refresh token.
    pub async fn sign_out(&self) {
        let mut s = self.state.lock().await;
        if s.signed_out.is_none()
            && let Err(e) = self.server.revoke(&self.meta, &s.refresh).await
        {
            log::warn!("revoking the grant at the server failed: {e}");
        }
        s.signed_out = Some("signed out on this device".into());
        s.access = None;
        if let Err(e) = self.store.delete(self.server.base.as_str()).await {
            log::warn!("could not delete the sign-in from the keyring: {e}");
        }
        self.tx.send_replace(Credential::SignedOut);
    }

    /// `GET` a JSON read: the access token, and on 401 one refresh and one retry.
    pub async fn get_json<T: for<'de> Deserialize<'de>>(&self, path: &str) -> NetResult<T> {
        let (token, generation) = self.access().await?;
        match self.server.get_json(&token, path).await {
            Err(NetError::Unauthorized) => {
                let (token, _) = self.unauthorized(generation).await?;
                self.server.get_json(&token, path).await
            }
            other => other,
        }
    }

    /// `GET` or `POST` a JSON body (the agent integration's reads and writes): the access token,
    /// and on 401 one refresh and one retry, as [`Grant::get_json`].
    pub async fn send_json(
        &self,
        method: reqwest::Method,
        path: &str,
        body: Option<&serde_json::Value>,
    ) -> NetResult<serde_json::Value> {
        let (token, generation) = self.access().await?;
        match self
            .server
            .send_json(&token, method.clone(), path, body)
            .await
        {
            Err(NetError::Unauthorized) => {
                let (token, _) = self.unauthorized(generation).await?;
                self.server.send_json(&token, method, path, body).await
            }
            other => other,
        }
    }

    /// Retry only an authentication refusal. An ambiguous import failure may already have committed.
    pub async fn upload_quicken(
        &self,
        file: &[u8],
        request: &str,
        commit: bool,
    ) -> NetResult<serde_json::Value> {
        let (token, generation) = self.access().await?;
        match self
            .server
            .upload_quicken(&token, file, request, commit)
            .await
        {
            Err(NetError::Unauthorized) => {
                let (token, _) = self.unauthorized(generation).await?;
                self.server
                    .upload_quicken(&token, file, request, commit)
                    .await
            }
            other => other,
        }
    }

    /// Send a JSON write (`POST`, `PATCH`) whose refusal the caller reads (Needs attention: a
    /// 409 says what settled a row, a 422 why): the access token, and on 401 one refresh and one
    /// retry. The status and body come back whatever the status (see
    /// [`Server::send_json_status`]).
    pub async fn send_json_status(
        &self,
        method: reqwest::Method,
        path: &str,
        body: Option<&serde_json::Value>,
    ) -> NetResult<(u16, serde_json::Value)> {
        let (token, generation) = self.access().await?;
        match self
            .server
            .send_json_status(&token, method.clone(), path, body)
            .await
        {
            Err(NetError::Unauthorized) => {
                let (token, _) = self.unauthorized(generation).await?;
                self.server
                    .send_json_status(&token, method, path, body)
                    .await
            }
            other => other,
        }
    }

    /// `GET` a list read that answers either a bare array or a page (`{"items": [...]}`).
    pub async fn get_list<T: for<'de> Deserialize<'de>>(&self, path: &str) -> NetResult<Vec<T>> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum List<T> {
            Bare(Vec<T>),
            Page { items: Vec<T> },
        }
        Ok(match self.get_json::<List<T>>(path).await? {
            List::Bare(v) | List::Page { items: v } => v,
        })
    }

    /// The account's whole register (All activity plus upcoming), newest first.
    pub async fn register(self: &Arc<Self>, account_name: &str) -> NetResult<(String, Vec<Row>)> {
        #[derive(Deserialize)]
        struct Page {
            items: Vec<ApiTransaction>,
            total: usize,
        }
        let accounts: Vec<ApiAccount> = self.get_list("/accounts").await?;
        let account = accounts
            .into_iter()
            .find(|a| a.name == account_name)
            .ok_or_else(|| NetError::Other(format!("no account named {account_name:?}")))?;
        const LIMIT: usize = 200;
        let q = |offset: usize| {
            format!(
                "/transactions?account={}&status=pending&status=posted&status=expected&limit={LIMIT}&offset={offset}",
                account.id
            )
        };
        let first: Page = self.get_json(&q(0)).await?;
        let total = first.total;
        let mut pages: Vec<Option<Vec<ApiTransaction>>> =
            (0..total.div_ceil(LIMIT)).map(|_| None).collect();
        if let Some(p) = pages.first_mut() {
            *p = Some(first.items);
        }
        // Eight requests in flight.
        let offsets: Vec<usize> = (1..pages.len()).collect();
        for chunk in offsets.chunks(8) {
            let futs = chunk.iter().map(|&i| {
                let this = self.clone();
                let path = q(i * LIMIT);
                async move { (i, this.get_json::<Page>(&path).await) }
            });
            for (i, page) in futures::future::join_all(futs).await {
                pages[i] = Some(page?.items);
            }
        }
        let rows: Vec<Row> = pages
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(ApiTransaction::into_row)
            .collect();
        Ok((account.name, rows))
    }
}

async fn persist(store: &dyn SecretStore, server: &str, refresh: &str) -> Persisted {
    match store.set(server, refresh).await {
        Ok(()) if store.persistent() => Persisted::Keyring,
        Ok(()) => Persisted::MemoryOnly,
        Err(e) => Persisted::Failed(e),
    }
}
