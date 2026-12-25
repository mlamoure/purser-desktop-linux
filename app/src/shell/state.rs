//! The app's shared state, one GPUI entity every view can read and observe: the configuration,
//! the [`Session`] the chrome shows, the Connect screen's [`Step`], and the signed-in
//! [`Grant`] pages read through ([`AppState::api`]).
//!
//! Connecting and signing in (DESIGN.md §3): a link or an address → discovery and the version
//! window → (Purser's CA) the person confirms the address and fingerprint → pairing is saved →
//! "Sign in with your browser" (OpenURI portal, PKCE S256, loopback redirect) → the grant, its
//! refresh token in the keyring. On the next start the stored sign-in resumes. A revoked grant
//! returns to the sign-in step with the server kept; a pin the server no longer matches stops
//! everything and asks to re-pair.

use crate::auth::{self, Callback, ConnectLink, Loopback, Pkce, Trust};
use crate::config::Config;
use crate::connect::{self, Step};
use crate::desktop;
use crate::grant::{Credential, Grant, Persisted};
use crate::live::{self, LiveEvent};
use crate::model::{self, AccountSummary, ApiAccount, Connection, Session};
use crate::net::{self, Metadata, NetError, Server};
use crate::pairing::{self, Paired};
use crate::report;
use crate::secrets::{KeyringStore, MemoryStore, SecretStore};
use gpui::{AsyncApp, Context, Task, WeakEntity};
use serde::Deserialize;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// How long the browser has to come back.
const BROWSER_TIMEOUT: Duration = Duration::from_secs(600);
/// How long the keyring may take to open (it may ask the person to unlock it).
const KEYRING_TIMEOUT: Duration = Duration::from_secs(120);

/// When to refresh an access token that lasts `expires_in` seconds: a minute before it ends,
/// or halfway through a short one (L19).
pub fn refresh_delay(expires_in: Option<u64>) -> Option<Duration> {
    let s = expires_in?;
    Some(Duration::from_secs(if s > 120 { s - 60 } else { s / 2 }))
}

/// An `auth_required` within this long of getting a token is answered with that token (the
/// server noticed our own refresh); later, the app refreshes first (L19).
const TOKEN_FRESH: Duration = Duration::from_secs(25);

pub struct AppState {
    pub config: Config,
    pub session: Session,
    /// The signed-in grant: every read goes through it (it refreshes the access token).
    pub api: Option<Arc<Grant>>,
    /// The Connect screen's step; [`Step::Done`] when signed in.
    pub step: Step,
    /// The device name the Connect screen offers (the paired one, else the host name).
    pub device_name: String,
    paired: Option<Paired>,
    store: Option<Arc<dyn SecretStore>>,
    /// Why the keyring is not used, when it is not.
    pub keyring_problem: Option<String>,
    /// Cancels the browser wait.
    cancel: Option<Arc<AtomicBool>>,
    /// Bumped by every flow; a result from an older flow is dropped.
    attempt: u64,
    /// The live socket's token (#5): when it arrived and its generation, and the timer that
    /// refreshes it a minute before it ends.
    token_at: Option<Instant>,
    live_generation: u64,
    refresh_timer: Option<Task<()>>,
    /// The session's own live reads: the accounts (sidebar balances) and Needs attention.
    live_accounts: Option<live::Subscription>,
    live_attention: Option<live::Subscription>,
    live_feeds: Option<live::Subscription>,
    /// The server says this copy was started inert (`/auth/me`'s `inert`, decision 200): no bank
    /// syncs and no outbound calls. Every page shows the web's warning.
    pub inert: bool,
    /// The signed-in session holds the admin scope (`/auth/me`'s `scopes`): admin-only controls
    /// show, as the web's `useIsAdmin` (the server still enforces the scope).
    pub admin: bool,
    /// The bank feeds (`GET /connections`), for the status line; `None` before they are read or
    /// when the read failed (the status line then says nothing about them).
    pub feeds: Option<Vec<crate::accounts::ApiConnection>>,
    /// Why the accounts could not be read, for the sidebar; cleared by the next answer.
    pub accounts_error: Option<String>,
    /// The browser sign-in's address while it is pending: the Connect screen's "Open the
    /// browser again" and "Copy sign-in link".
    pub sign_in_url: Option<String>,
}

impl AppState {
    pub fn new(config: Config) -> Self {
        let mut session = Session::default();
        let paired = if config.synthetic {
            None
        } else {
            config.config_dir.as_deref().and_then(pairing::load)
        };
        let step = if config.synthetic {
            session.connection = Connection::Synthetic;
            session.groups = model::group_accounts(&model::synthetic_accounts());
            session.accounts_loaded = true;
            session.attention = Some(3);
            Step::Done
        } else if paired.is_some() {
            Step::OpeningKeyring
        } else {
            Step::Link { error: None }
        };
        let device_name = paired
            .as_ref()
            .map(|p| p.device_name.clone())
            .unwrap_or_else(auth::default_device_name);
        let mut this = AppState {
            config,
            session,
            api: None,
            step: Step::Done,
            device_name,
            paired,
            store: None,
            keyring_problem: None,
            cancel: None,
            attempt: 0,
            token_at: None,
            live_generation: 0,
            refresh_timer: None,
            live_accounts: None,
            live_attention: None,
            live_feeds: None,
            inert: false,
            admin: false,
            feeds: None,
            accounts_error: None,
            sign_in_url: None,
        };
        if this.config.synthetic {
            this.feeds = crate::overview::synthetic::answer("/connections")
                .and_then(|v| serde_json::from_value(v).ok());
        }
        this.show_server();
        this.step = step;
        this.session.connection = this.connection_for_step();
        this
    }

    /// Start the flows a fresh app needs: the link it was opened with, a stored sign-in, and
    /// links that arrive later. The shell calls this once.
    pub fn start(&mut self, cx: &mut Context<Self>) {
        if let Some(rx) = self.config.links.clone() {
            cx.spawn(async move |this, cx| {
                while let Ok(link) = rx.recv().await {
                    if this
                        .update(cx, |this, cx| this.incoming_link(&link, cx))
                        .is_err()
                    {
                        break;
                    }
                }
            })
            .detach();
        }
        if self.config.synthetic {
            return;
        }
        if let Some(link) = self.config.link.clone() {
            self.submit_link(&link, cx);
        } else if self.paired.is_some() {
            self.resume(cx);
        }
        self.report_step(cx);
    }

    // ---- steps -------------------------------------------------------------------------------

    fn set_step(&mut self, step: Step, cx: &mut Context<Self>) {
        self.step = step;
        self.session.connection = self.connection_for_step();
        self.report_step(cx);
        cx.notify();
    }

    fn report_step(&self, cx: &mut Context<Self>) {
        let mut data = serde_json::json!({"step": self.step.kind()});
        match &self.step {
            Step::Link { error: Some(e) } | Step::SignIn { error: Some(e), .. } => {
                data["error"] = e.clone().into();
            }
            Step::SignIn {
                notice: Some(n), ..
            } => data["notice"] = n.clone().into(),
            Step::Offline { error } => data["error"] = error.clone().into(),
            Step::Confirm { link, .. } | Step::Checking { link } => {
                data["server"] = link.server.as_str().into();
                data["fingerprint"] = connect::fingerprint_words(link).into();
            }
            Step::IdentityChanged { pinned, presented } => {
                data["pinned"] = auth::format_fingerprint(pinned).into();
                data["presented"] = presented.as_ref().map(auth::format_fingerprint).into();
            }
            _ => {}
        }
        report::event(cx, "connect_step", data);
    }

    fn connection_for_step(&self) -> Connection {
        match &self.step {
            Step::Link { error } => Connection::NotConnected(match error {
                Some(_) => "no server yet".into(),
                None => "no server".into(),
            }),
            Step::Checking { .. } => Connection::Busy("contacting your server"),
            Step::Confirm { .. } => Connection::NotConnected("not paired yet".into()),
            Step::OpeningKeyring => Connection::Busy("opening your keyring"),
            Step::Resuming => Connection::Busy("signing in"),
            Step::SignIn { .. } => Connection::Ready,
            Step::Waiting => Connection::Busy("waiting for the browser"),
            Step::Offline { error } => Connection::Failed(error.clone()),
            Step::IdentityChanged { .. } => Connection::IdentityChanged,
            Step::Done if self.config.synthetic => Connection::Synthetic,
            Step::Done => Connection::SignedIn,
        }
    }

    /// The server and trust the chrome shows: the link being looked at, else the paired one.
    fn show_server(&mut self) {
        let link = match &self.step {
            Step::Checking { link } | Step::Confirm { link, .. } => Some(link.clone()),
            _ => self.paired.as_ref().map(|p| p.link.clone()),
        };
        self.session.server = link.as_ref().map(ConnectLink::host_line);
        self.session.trust = link.map(|l| match l.trust {
            Trust::PurserCa(_) => model::Trust::PinnedCa,
            Trust::System => model::Trust::System,
        });
    }

    fn next_attempt(&mut self) -> u64 {
        self.attempt += 1;
        if let Some(c) = self.cancel.take() {
            c.store(true, Ordering::SeqCst);
        }
        self.attempt
    }

    /// The paired server's address for sentences (`host:port`).
    pub fn server_words(&self) -> String {
        self.paired
            .as_ref()
            .map(|p| p.link.host_line())
            .unwrap_or_else(|| "your server".into())
    }

    pub fn paired(&self) -> Option<&Paired> {
        self.paired.as_ref()
    }

    // ---- link → confirm → paired ---------------------------------------------------------------

    /// A link or address the person pasted, or the app was opened with.
    pub fn submit_link(&mut self, input: &str, cx: &mut Context<Self>) {
        let link = match ConnectLink::parse_input(input) {
            Ok(l) => l,
            Err(e) => {
                report::event(
                    cx,
                    "link_refused",
                    serde_json::json!({"error": format!("{e:?}")}),
                );
                self.set_step(
                    Step::Link {
                        error: Some(e.to_string()),
                    },
                    cx,
                );
                return;
            }
        };
        let attempt = self.next_attempt();
        let replaces = self
            .paired
            .as_ref()
            .filter(|p| p.link.server != link.server)
            .map(|p| p.link.host_line());
        self.set_step(Step::Checking { link: link.clone() }, cx);
        self.show_server();
        let rx = net::spawn(contact(link.clone()));
        cx.spawn(async move |this, cx| {
            let result = rx.recv().await.unwrap_or_else(|e| Err(Contact::Net(NetError::Other(e.to_string()))));
            this.update(cx, |this, cx| {
                if this.attempt != attempt {
                    return;
                }
                let host = link.host_line();
                match result {
                    Ok((_, meta)) => {
                        report::event(cx, "server_checked", serde_json::json!({
                            "server": link.server.as_str(), "version": meta.purser_version,
                            "trust": if matches!(link.trust, Trust::System) { "system" } else { "purser_ca" },
                        }));
                        match link.trust {
                            Trust::PurserCa(_) => this.set_step(
                                Step::Confirm { link, server_version: meta.purser_version, replaces },
                                cx,
                            ),
                            // System trust: the certificate is checked the ordinary way, so
                            // there is nothing to compare by hand.
                            Trust::System => this.pair(link, cx),
                        }
                    }
                    Err(e) => {
                        let msg = match e {
                            Contact::Net(NetError::IdentityChanged { presented, .. }) => {
                                connect::wrong_fingerprint(&host, presented)
                            }
                            Contact::Net(NetError::Untrusted(why)) => format!(
                                "This computer does not trust the certificate of {host} ({why}). \
                                 If your Purser uses its own certificate, connect with the link \
                                 from Settings → Agents & API → Signed-in devices → Connect a device."
                            ),
                            Contact::Net(e) => format!("Could not connect to {host}: {e}."),
                            Contact::Version(m) => m,
                        };
                        report::event(cx, "server_refused", serde_json::json!({"server": link.server.as_str(), "error": msg}));
                        this.set_step(Step::Link { error: Some(msg) }, cx);
                        this.show_server();
                    }
                }
            })
            .ok();
        })
        .detach();
    }

    /// The person confirmed the address and fingerprint on the Confirm step.
    pub fn confirm(&mut self, cx: &mut Context<Self>) {
        if let Step::Confirm { link, .. } = self.step.clone() {
            self.pair(link, cx);
        }
    }

    /// Back from Confirm, Checking, or a link that arrived while signed in.
    pub fn cancel_link(&mut self, cx: &mut Context<Self>) {
        self.next_attempt();
        let back = if self.api.is_some() {
            Step::Done
        } else if self.paired.is_some() {
            Step::SignIn {
                notice: None,
                error: None,
            }
        } else {
            Step::Link { error: None }
        };
        self.set_step(back, cx);
        self.show_server();
    }

    /// Save the pairing (replacing any other server: one per install in the beta) and go to
    /// the sign-in step.
    fn pair(&mut self, link: ConnectLink, cx: &mut Context<Self>) {
        let same = self.paired.as_ref().is_some_and(|p| p.link == link);
        if !same {
            self.sign_out_quietly(cx);
            if let Some(old) = self.paired.take() {
                self.forget_secret(old.link.server.to_string());
            }
        }
        let paired = Paired {
            link: link.clone(),
            device_name: self.device_name.clone(),
        };
        if let Some(dir) = &self.config.config_dir
            && let Err(e) = pairing::save(dir, &paired)
        {
            log::warn!("could not save the paired server: {e}");
        }
        report::event(
            cx,
            "paired",
            serde_json::json!({
                "server": link.server.as_str(),
                "fingerprint": connect::fingerprint_words(&link),
            }),
        );
        self.paired = Some(paired);
        self.show_server();
        if same && self.api.is_some() {
            self.set_step(Step::Done, cx);
        } else {
            self.set_step(
                Step::SignIn {
                    notice: None,
                    error: None,
                },
                cx,
            );
        }
    }

    /// A link that arrived while the app runs (a second start).
    pub fn incoming_link(&mut self, link: &str, cx: &mut Context<Self>) {
        report::event(
            cx,
            "link_received",
            serde_json::json!({"empty": link.is_empty()}),
        );
        if link.is_empty() {
            return;
        }
        if self.config.synthetic {
            return;
        }
        if matches!(self.step, Step::Waiting) {
            self.cancel_sign_in(cx);
        }
        self.submit_link(link, cx);
    }

    /// From the sign-in step: forget this server and connect to another.
    pub fn forget_server(&mut self, cx: &mut Context<Self>) {
        self.next_attempt();
        if matches!(self.step, Step::IdentityChanged { .. }) {
            // Nothing is sent to a server whose identity changed.
            self.drop_grant(cx);
        } else {
            self.sign_out_quietly(cx);
        }
        if let Some(old) = self.paired.take() {
            self.forget_secret(old.link.server.to_string());
        }
        if let Some(dir) = &self.config.config_dir {
            let _ = pairing::forget(dir);
        }
        report::event(cx, "server_forgotten", serde_json::json!({}));
        self.set_step(Step::Link { error: None }, cx);
        self.show_server();
    }

    /// From the identity-changed step: re-pair (a new link is needed; the new authority is
    /// never taken from the connection itself).
    pub fn repair(&mut self, cx: &mut Context<Self>) {
        self.forget_server(cx);
    }

    // ---- the keyring -----------------------------------------------------------------------------

    fn forget_secret(&self, server: String) {
        if let Some(store) = self.store.clone() {
            net::spawn(async move { store.delete(&server).await });
        }
    }

    /// The keyring, opened once (in the tests and without a keyring: memory).
    async fn store(
        this: &WeakEntity<Self>,
        cx: &mut AsyncApp,
    ) -> anyhow::Result<Arc<dyn SecretStore>> {
        let (have, memory) =
            this.read_with(cx, |s, _| (s.store.clone(), s.config.memory_secrets))?;
        if let Some(s) = have {
            return Ok(s);
        }
        let opened: Result<Arc<dyn SecretStore>, String> = if memory {
            Ok(MemoryStore::new())
        } else {
            net::spawn(async {
                match tokio::time::timeout(KEYRING_TIMEOUT, KeyringStore::open()).await {
                    Ok(Ok(k)) => Ok(Arc::new(k) as Arc<dyn SecretStore>),
                    Ok(Err(e)) => Err(e),
                    Err(_) => Err("the keyring did not open in time".into()),
                }
            })
            .recv()
            .await?
        };
        this.update(cx, |s, cx| {
            let store = match opened {
                Ok(store) => store,
                Err(why) => {
                    log::warn!("no keyring: {why}");
                    report::event(cx, "keyring_unavailable", serde_json::json!({"error": why}));
                    s.keyring_problem = Some(connect::keyring_missing(&why));
                    MemoryStore::new()
                }
            };
            s.session.memory_only = !store.persistent();
            s.store = Some(store.clone());
            store
        })
    }

    // ---- resume a stored sign-in -----------------------------------------------------------------

    fn resume(&mut self, cx: &mut Context<Self>) {
        let Some(paired) = self.paired.clone() else {
            return;
        };
        let attempt = self.next_attempt();
        self.set_step(Step::OpeningKeyring, cx);
        cx.spawn(async move |this, cx| {
            let Ok(store) = Self::store(&this, cx).await else { return };
            let key = paired.link.server.to_string();
            let token = {
                let store = store.clone();
                net::spawn(async move { store.get(&key).await }).recv().await
            };
            let token = match token {
                Ok(Ok(t)) => t,
                Ok(Err(e)) => {
                    log::warn!("reading the stored sign-in failed: {e}");
                    None
                }
                Err(_) => None,
            };
            let Some(token) = token else {
                this.update(cx, |this, cx| {
                    if this.attempt == attempt {
                        this.set_step(Step::SignIn { notice: None, error: None }, cx);
                    }
                })
                .ok();
                return;
            };
            this.update(cx, |this, cx| {
                if this.attempt == attempt {
                    this.set_step(Step::Resuming, cx);
                }
            })
            .ok();
            let link = paired.link.clone();
            let result = net::spawn(async move {
                let (server, meta) = contact(link).await?;
                let grant = Grant::resume(server, meta, store, token);
                // The first read refreshes: that proves the grant is still live.
                grant.access().await.map_err(Contact::Net)?;
                Ok(grant)
            })
            .recv()
            .await
            .unwrap_or_else(|e| Err(Contact::Net(NetError::Other(e.to_string()))));
            this.update(cx, |this, cx| {
                if this.attempt != attempt {
                    return;
                }
                match result {
                    Ok(grant) => {
                        report::event(cx, "signed_in", serde_json::json!({"how": "stored", "refreshes": grant.refresh_count()}));
                        this.signed_in(grant, cx);
                    }
                    Err(e) => this.contact_failed(e, cx),
                }
            })
            .ok();
        })
        .detach();
    }

    /// Try the stored sign-in again (the Offline step).
    pub fn retry(&mut self, cx: &mut Context<Self>) {
        self.resume(cx);
    }

    fn contact_failed(&mut self, e: Contact, cx: &mut Context<Self>) {
        report::event(
            cx,
            "connect_failed",
            serde_json::json!({"error": e.to_string()}),
        );
        match e {
            Contact::Net(NetError::IdentityChanged { pinned, presented }) => {
                self.drop_grant(cx);
                self.set_step(Step::IdentityChanged { pinned, presented }, cx);
            }
            Contact::Net(NetError::InvalidGrant(_)) => self.revoked(cx),
            Contact::Net(e) => self.set_step(
                Step::Offline {
                    error: e.to_string(),
                },
                cx,
            ),
            Contact::Version(m) => self.set_step(Step::Offline { error: m }, cx),
        }
    }

    // ---- sign in -------------------------------------------------------------------------------

    pub fn can_sign_in(&self) -> bool {
        self.paired.is_some() && matches!(self.step, Step::SignIn { .. })
    }

    pub fn set_device_name(&mut self, name: &str) {
        self.device_name = name.to_string();
    }

    /// "Sign in with your browser": OpenURI portal, PKCE S256 + state, loopback redirect.
    pub fn sign_in(&mut self, cx: &mut Context<Self>) {
        let Some(mut paired) = self.paired.clone() else {
            return;
        };
        if !matches!(self.step, Step::SignIn { .. }) {
            return;
        }
        let device_name = auth::clean_device_name(&self.device_name);
        self.device_name = device_name.clone();
        if paired.device_name != device_name {
            paired.device_name = device_name.clone();
            if let Some(dir) = &self.config.config_dir {
                let _ = pairing::save(dir, &paired);
            }
            self.paired = Some(paired.clone());
        }
        let attempt = self.next_attempt();
        let cancel = Arc::new(AtomicBool::new(false));
        self.cancel = Some(cancel.clone());
        self.set_step(Step::Waiting, cx);
        cx.spawn(async move |this, cx| {
            let result = sign_in_flow(&this, cx, paired.link, device_name, cancel).await;
            this.update(cx, |this, cx| {
                if this.attempt != attempt {
                    return;
                }
                this.cancel = None;
                match result {
                    Ok((grant, persisted)) => {
                        report::event(
                            cx,
                            "signed_in",
                            serde_json::json!({
                                "how": "browser",
                                "refresh_token": match &persisted {
                                    Persisted::Keyring => "keyring".to_string(),
                                    Persisted::MemoryOnly => "memory".to_string(),
                                    Persisted::Failed(e) => format!("failed: {e}"),
                                },
                            }),
                        );
                        this.signed_in(grant, cx);
                    }
                    Err(Contact::Net(NetError::IdentityChanged { pinned, presented })) => {
                        report::event(
                            cx,
                            "sign_in_failed",
                            serde_json::json!({"error": "identity changed"}),
                        );
                        this.set_step(Step::IdentityChanged { pinned, presented }, cx);
                    }
                    Err(e) => {
                        let msg = e.to_string();
                        report::event(cx, "sign_in_failed", serde_json::json!({"error": msg}));
                        this.set_step(
                            Step::SignIn {
                                notice: None,
                                error: Some(msg),
                            },
                            cx,
                        );
                    }
                }
            })
            .ok();
        })
        .detach();
    }

    /// Stop waiting for the browser.
    pub fn cancel_sign_in(&mut self, cx: &mut Context<Self>) {
        if matches!(self.step, Step::Waiting) {
            self.next_attempt();
            report::event(cx, "sign_in_cancelled", serde_json::json!({}));
            self.set_step(
                Step::SignIn {
                    notice: None,
                    error: None,
                },
                cx,
            );
        }
    }

    fn signed_in(&mut self, grant: Arc<Grant>, cx: &mut Context<Self>) {
        self.api = Some(grant.clone());
        self.set_step(Step::Done, cx);
        self.watch_grant(grant.clone(), cx);
        self.load_session(cx);
        self.start_live(grant, cx);
    }

    /// Follow the grant: when the server ends it, back to the sign-in step.
    fn watch_grant(&mut self, grant: Arc<Grant>, cx: &mut Context<Self>) {
        let mut rx = grant.watch();
        cx.spawn(async move |this, cx| {
            loop {
                if rx.changed().await.is_err() {
                    return;
                }
                let credential = rx.borrow_and_update().clone();
                let still_current = this
                    .update(cx, |this, cx| {
                        let current = this.api.as_ref().is_some_and(|g| Arc::ptr_eq(g, &grant));
                        if !current {
                            return false;
                        }
                        match credential {
                            Credential::Access {
                                token,
                                generation,
                                expires_in,
                            } => {
                                report::event(
                                    cx,
                                    "token_refreshed",
                                    serde_json::json!({"generation": generation, "expires_in": expires_in}),
                                );
                                this.token_at = Some(Instant::now());
                                this.live_generation = generation;
                                // The open socket re-authenticates with it (an `auth` frame).
                                live::set_token(token, cx);
                                this.schedule_refresh(expires_in, cx);
                                true
                            }
                            Credential::SignedOut => {
                                this.revoked(cx);
                                false
                            }
                            Credential::Pending => true,
                        }
                    })
                    .unwrap_or(false);
                if !still_current {
                    return;
                }
            }
        })
        .detach();
    }

    /// The server ended the grant (revoked, expired, or a refresh token presented twice):
    /// back to the sign-in step, server kept.
    pub fn revoked(&mut self, cx: &mut Context<Self>) {
        // `access_ended` is the live check's name for it (#5).
        report::event(cx, "access_ended", serde_json::json!({"why": "revoked"}));
        self.next_attempt();
        self.api = None;
        self.stop_live(cx);
        self.clear_data();
        let notice = connect::signed_out_notice(&self.server_words());
        self.set_step(
            Step::SignIn {
                notice: Some(notice),
                error: None,
            },
            cx,
        );
    }

    /// A read failed: if it says the grant is over or the server's identity changed, act on
    /// it. Pages call this with their errors.
    pub fn request_failed(&mut self, e: &NetError, cx: &mut Context<Self>) {
        match e {
            NetError::InvalidGrant(_) if self.api.is_some() => self.revoked(cx),
            NetError::IdentityChanged { pinned, presented } => {
                self.drop_grant(cx);
                self.set_step(
                    Step::IdentityChanged {
                        pinned: *pinned,
                        presented: *presented,
                    },
                    cx,
                );
            }
            _ => {}
        }
    }

    fn clear_data(&mut self) {
        self.session.user = None;
        self.session.groups.clear();
        self.session.accounts_loaded = false;
        self.session.attention = None;
        self.inert = false;
        self.feeds = None;
        self.accounts_error = None;
    }

    /// Leaving a server (another one replaces it, or the person forgets it): revoke this
    /// device's grant there too, in the background.
    fn sign_out_quietly(&mut self, cx: &mut Context<Self>) {
        if let Some(grant) = self.api.take() {
            net::spawn(async move { grant.sign_out().await });
        }
        self.stop_live(cx);
        self.clear_data();
    }

    fn drop_grant(&mut self, cx: &mut Context<Self>) {
        self.api = None;
        self.stop_live(cx);
        self.clear_data();
    }

    /// Sign out on this device: revoke the grant at the server, delete the refresh token, and
    /// go back to the sign-in step with the server kept.
    pub fn sign_out(&mut self, cx: &mut Context<Self>) {
        if self.config.synthetic {
            if self.session.connection == Connection::Synthetic {
                report::event(cx, "signed_out", serde_json::json!({}));
            }
            self.clear_data();
            self.session.connection =
                Connection::NotConnected("signed out of synthetic data".into());
            cx.notify();
            return;
        }
        let Some(grant) = self.api.take() else { return };
        self.stop_live(cx);
        report::event(cx, "signed_out", serde_json::json!({}));
        net::spawn(async move { grant.sign_out().await });
        self.next_attempt();
        self.clear_data();
        self.set_step(
            Step::SignIn {
                notice: None,
                error: None,
            },
            cx,
        );
    }

    /// Read what the chrome shows: the accounts, the Needs attention count, the user.
    fn load_session(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else { return };
        let rx = net::spawn(async move {
            let accounts: Vec<ApiAccount> = api.get_list("/accounts?include_balances=true").await?;
            #[derive(Deserialize)]
            struct Summary {
                counted: u32,
            }
            let attention = api
                .get_json::<Summary>("/attention/summary")
                .await
                .ok()
                .map(|s| s.counted);
            let me = api.get_json::<serde_json::Value>("/auth/me").await.ok();
            let user = me.as_ref().and_then(|v| {
                v.pointer("/user/email")
                    .and_then(|e| e.as_str())
                    .map(String::from)
            });
            let inert = me.as_ref().is_some_and(|v| v["inert"] == true);
            let admin = me.as_ref().is_some_and(|v| {
                v["scopes"]
                    .as_array()
                    .is_some_and(|s| s.iter().any(|x| x == "admin"))
            });
            Ok::<_, NetError>((accounts, attention, user, inert, admin))
        });
        cx.spawn(async move |this, cx| {
            let result = rx
                .recv()
                .await
                .unwrap_or_else(|e| Err(NetError::Other(e.to_string())));
            this.update(cx, |this, cx| {
                match result {
                    Ok((accounts, attention, user, inert, admin)) => {
                        let accounts: Vec<AccountSummary> = accounts
                            .into_iter()
                            .filter_map(ApiAccount::into_summary)
                            .collect();
                        report::event(
                            cx,
                            "session_loaded",
                            serde_json::json!({"accounts": accounts.len(), "attention": attention}),
                        );
                        this.session.groups = model::group_accounts(&accounts);
                        this.session.accounts_loaded = true;
                        this.session.attention = attention;
                        this.session.user = user;
                        this.inert = inert;
                        this.admin = admin;
                        this.accounts_error = None;
                    }
                    Err(e) => {
                        this.accounts_error = Some(crate::kit::notice::error_sentence(&e).0);
                        report::event(
                            cx,
                            "session_failed",
                            serde_json::json!({"error": e.to_string()}),
                        );
                        this.request_failed(&e, cx);
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Re-read the chrome's data (Sync now, a page's refresh).
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        self.load_session(cx);
    }
}

// ---- live updates and the token (issue #5, L19) ---------------------------------------------------

impl AppState {
    /// Open the live socket with the grant's current token and subscribe to the session's own
    /// reads. Later tokens reach the socket through [`AppState::watch_grant`].
    fn start_live(&mut self, grant: Arc<Grant>, cx: &mut Context<Self>) {
        let current = grant.watch().borrow().clone();
        let Credential::Access {
            token,
            generation,
            expires_in,
        } = current
        else {
            return;
        };
        self.token_at = Some(Instant::now());
        self.live_generation = generation;
        live::start(grant.server.clone(), token, cx);
        self.live_accounts = Some(live::subscribe(
            cx,
            "accounts",
            "/accounts",
            live::protocol::query(&[("include_balances", "true")]),
        ));
        self.live_attention = Some(live::subscribe(
            cx,
            "attention",
            "/attention/summary",
            Default::default(),
        ));
        self.live_feeds = Some(live::subscribe(
            cx,
            "feeds",
            "/connections",
            Default::default(),
        ));
        self.schedule_refresh(expires_in, cx);
    }

    fn stop_live(&mut self, cx: &mut Context<Self>) {
        live::stop(cx);
        self.live_accounts = None;
        self.live_attention = None;
        self.live_feeds = None;
        self.refresh_timer = None;
        self.token_at = None;
    }

    /// What the live hub says, for the session.
    pub fn on_live(&mut self, ev: &LiveEvent, cx: &mut Context<Self>) {
        match ev {
            LiveEvent::Answer {
                id,
                status: 200,
                body,
                ..
            } => {
                if self.live_accounts.as_ref().is_some_and(|s| s.id() == id) {
                    self.accounts_answer(body, cx);
                } else if self.live_attention.as_ref().is_some_and(|s| s.id() == id)
                    && let Some(n) = body.get("counted").and_then(|v| v.as_u64())
                {
                    self.session.attention = u32::try_from(n).ok();
                    cx.notify();
                } else if self.live_feeds.as_ref().is_some_and(|s| s.id() == id) {
                    let items = body.get("items").unwrap_or(body);
                    self.feeds = serde_json::from_value(items.clone()).ok();
                    cx.notify();
                }
            }
            // A refused feeds read (a member's token without the scope, an older server): the
            // status line leaves the feeds out rather than guess.
            LiveEvent::Answer { id, .. }
                if self.live_feeds.as_ref().is_some_and(|s| s.id() == id) =>
            {
                self.feeds = None;
                cx.notify();
            }
            LiveEvent::TokenNeeded => self.token_needed(cx),
            // The socket closed with 4401: refresh once; a refused refresh signs out.
            LiveEvent::Unauthorized => self.refresh("unauthorized", cx),
            _ => {}
        }
    }

    fn accounts_answer(&mut self, body: &serde_json::Value, cx: &mut Context<Self>) {
        let items = body.get("items").unwrap_or(body);
        let Ok(accounts) = serde_json::from_value::<Vec<ApiAccount>>(items.clone()) else {
            return;
        };
        let accounts: Vec<AccountSummary> = accounts
            .into_iter()
            .filter_map(ApiAccount::into_summary)
            .collect();
        let groups = model::group_accounts(&accounts);
        if groups != self.session.groups {
            report::event(
                cx,
                "session_live",
                serde_json::json!({"accounts": accounts.len()}),
            );
            self.session.groups = groups;
            self.session.accounts_loaded = true;
            cx.notify();
        }
    }

    /// `auth_required`: the server saw the token replaced. Right after our own refresh, send
    /// the token we have; otherwise refresh first.
    fn token_needed(&mut self, cx: &mut Context<Self>) {
        let Some(grant) = self.api.clone() else {
            return;
        };
        let fresh = self.token_at.is_some_and(|t| t.elapsed() < TOKEN_FRESH);
        let current = grant.watch().borrow().clone();
        match current {
            Credential::Access { token, .. } if fresh => live::set_token(token, cx),
            _ => self.refresh("auth_required", cx),
        }
    }

    fn schedule_refresh(&mut self, expires_in: u64, cx: &mut Context<Self>) {
        let Some(delay) = refresh_delay(Some(expires_in)) else {
            return;
        };
        self.refresh_timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(delay).await;
            this.update(cx, |this, cx| this.refresh("expiring", cx))
                .ok();
        }));
    }

    /// Refresh through the grant (one refresh at a time; a generation already replaced is not
    /// refreshed again). The new token reaches the socket through the grant's watch; a refused
    /// grant signs out the same way. A failure that may pass is tried again in 30 seconds.
    fn refresh(&mut self, why: &'static str, cx: &mut Context<Self>) {
        let Some(grant) = self.api.clone() else {
            return;
        };
        let generation = self.live_generation;
        let rx = net::spawn(async move { grant.unauthorized(generation).await });
        cx.spawn(async move |this, cx| {
            let result = rx
                .recv()
                .await
                .unwrap_or_else(|e| Err(NetError::Other(e.to_string())));
            this.update(cx, |this, cx| match result {
                Ok(_) | Err(NetError::InvalidGrant(_)) => {}
                Err(NetError::IdentityChanged { pinned, presented }) => {
                    this.drop_grant(cx);
                    this.set_step(Step::IdentityChanged { pinned, presented }, cx);
                }
                Err(e) => {
                    report::event(
                        cx,
                        "token_refresh_failed",
                        serde_json::json!({"why": why, "error": e.to_string()}),
                    );
                    this.refresh_timer = Some(cx.spawn(async move |this, cx| {
                        cx.background_executor()
                            .timer(Duration::from_secs(30))
                            .await;
                        this.update(cx, |this, cx| this.refresh(why, cx)).ok();
                    }));
                }
            })
            .ok();
        })
        .detach();
    }
}

/// Why connecting did not work.
#[derive(Debug)]
pub enum Contact {
    Net(NetError),
    /// Outside the version window: the sentence says which side to update.
    Version(String),
}

impl std::fmt::Display for Contact {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Contact::Net(e) => e.fmt(f),
            Contact::Version(m) => f.write_str(m),
        }
    }
}

/// The server's release, as its discovery document last said (the "Copy logs" header).
static SERVER_VERSION: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

pub fn server_version() -> Option<String> {
    SERVER_VERSION.lock().ok().and_then(|v| v.clone())
}

/// Discovery and the version window, over the link's trust.
pub async fn contact(link: ConnectLink) -> Result<(Server, Metadata), Contact> {
    let server = Server::new(&link).map_err(Contact::Net)?;
    let meta = server.discover().await.map_err(Contact::Net)?;
    if let Ok(mut v) = SERVER_VERSION.lock() {
        v.clone_from(&meta.purser_version);
    }
    let window = crate::version::check(
        crate::version::current(),
        meta.purser_version.as_deref(),
        meta.purser_oldest_client_version.as_deref(),
    );
    if !window.is_supported() {
        return Err(Contact::Version(window.message().unwrap_or_default()));
    }
    if let Some(note) = window.message() {
        // Supported, one release behind the server: worth a line in the log, not a refusal.
        log::info!("{note}");
    }
    Ok((server, meta))
}

async fn sign_in_flow(
    this: &WeakEntity<AppState>,
    cx: &mut AsyncApp,
    link: ConnectLink,
    device_name: String,
    cancel: Arc<AtomicBool>,
) -> Result<(Arc<Grant>, Persisted), Contact> {
    let other = |e: &dyn std::fmt::Display| Contact::Net(NetError::Other(e.to_string()));
    let store = AppState::store(this, cx).await.map_err(|e| other(&e))?;
    let (server, meta) = net::spawn(contact(link))
        .recv()
        .await
        .map_err(|e| other(&e))??;
    let pkce = Pkce::new();
    let loopback = Loopback::bind().map_err(|e| other(&e))?;
    let redirect = loopback.redirect_uri.clone();
    let url = auth::authorize_url(&meta.authorization_endpoint, &redirect, &pkce, &device_name);
    let shown = url.to_string();
    this.update(cx, |s, cx| {
        s.sign_in_url = Some(shown);
        cx.notify();
    })
    .ok();
    // Listen before opening the browser, on a thread of its own.
    let (tx, rx) = async_channel::bounded(1);
    let (state, issuer, stop) = (pkce.state.clone(), meta.issuer.clone(), cancel.clone());
    std::thread::spawn(move || {
        let r = loopback.wait(&state, &issuer, BROWSER_TIMEOUT, &|| {
            stop.load(Ordering::SeqCst)
        });
        let _ = tx.send_blocking(r);
    });
    report::event_async(
        cx,
        "sign_in_step",
        serde_json::json!({"step": "opening your browser"}),
    );
    desktop::open_uri(url.as_str()).await.map_err(|e| {
        cancel.store(true, Ordering::SeqCst);
        other(&format!("the browser could not be opened: {e}"))
    })?;
    report::event_async(
        cx,
        "sign_in_step",
        serde_json::json!({"step": "waiting for the browser"}),
    );
    let code = match rx
        .recv()
        .await
        .map_err(|e| other(&e))?
        .map_err(|e| other(&e))?
    {
        Callback::Code(c) => c,
        Callback::Denied(e) => return Err(other(&format!("sign-in was refused ({e})"))),
    };
    report::event_async(
        cx,
        "sign_in_step",
        serde_json::json!({"step": "finishing sign-in"}),
    );
    let result = net::spawn(async move {
        let tokens = server
            .exchange(&meta, &code, &pkce.verifier, &redirect)
            .await
            .map_err(Contact::Net)?;
        Ok::<_, Contact>(Grant::from_exchange(server, meta, store, tokens).await)
    })
    .recv()
    .await
    .map_err(|e| other(&e))??;
    Ok(result)
}
