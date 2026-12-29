//! Talking to the person's Purser server (and nothing else): discovery, the token endpoint and
//! the reads, over HTTPS with the pinned CA or system trust. Runs on its own small Tokio
//! runtime; results go back to the UI through channels.
//!
//! Requests that carry an access token go through [`crate::grant::Grant`], which refreshes it.

pub(crate) mod bootstrap;
use crate::auth::{CLIENT_ID, ConnectLink, Trust};
use crate::tls::PinProbe;
use serde::Deserialize;
use std::sync::OnceLock;
use std::time::Duration;
use url::Url;

/// The network runtime: HTTP reads and the `/live` socket.
pub fn runtime() -> &'static tokio::runtime::Runtime {
    static RT: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
    RT.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("purser-net")
            .enable_all()
            .build()
            .expect("tokio runtime")
    })
}

/// Run a future on the network runtime and hand its result back to an async caller (GPUI).
pub fn spawn<T: Send + 'static>(
    fut: impl std::future::Future<Output = T> + Send + 'static,
) -> async_channel::Receiver<T> {
    let (tx, rx) = async_channel::bounded(1);
    runtime().spawn(async move {
        let _ = tx.send(fut.await).await;
    });
    rx
}

/// The app's User-Agent on every request and on the live socket.
pub const USER_AGENT: &str = concat!("purser-desktop-linux/", env!("CARGO_PKG_VERSION"));

/// Why a request to the server did not give an answer the app can use.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NetError {
    /// The pinned CA was not in the server's chain: the server's identity changed since
    /// pairing (DESIGN.md §3). Never accepted silently; the person re-pairs.
    IdentityChanged {
        pinned: [u8; 32],
        presented: Option<[u8; 32]>,
    },
    /// System trust refused the server's certificate.
    Untrusted(String),
    /// No answer: the server is down, the address is wrong, or the network is.
    Unreachable(String),
    /// 401 on an API read: the access token is no longer good.
    Unauthorized,
    /// The token endpoint said `invalid_grant`: the grant is revoked or expired.
    InvalidGrant(String),
    /// Any other HTTP answer.
    Status(u16, String),
    /// Anything else (an answer the app could not read).
    Other(String),
}

impl std::fmt::Display for NetError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            NetError::IdentityChanged { .. } => {
                f.write_str("this server's identity changed: re-pair this server")
            }
            NetError::Untrusted(e) => write!(
                f,
                "this computer does not trust the server's certificate ({e})"
            ),
            NetError::Unreachable(e) => write!(f, "the server did not answer ({e})"),
            NetError::Unauthorized => f.write_str("the server no longer accepts this sign-in"),
            NetError::InvalidGrant(e) => write!(f, "signed out by the server ({e})"),
            NetError::Status(s, body) if body.is_empty() => write!(f, "the server answered {s}"),
            NetError::Status(s, body) => write!(f, "the server answered {s}: {body}"),
            NetError::Other(e) => f.write_str(e),
        }
    }
}

impl std::error::Error for NetError {}

pub type NetResult<T> = Result<T, NetError>;

/// How long the app waits for the server. No limit is on a whole request: one that is still
/// receiving is never cut, however long it takes.
#[derive(Clone, Copy, Debug)]
pub struct Timeouts {
    /// Opening a connection (name lookup, TCP and TLS).
    pub connect: Duration,
    /// The other end's computer has confirmed nothing for this long, not even the kernel's own
    /// probes: the way there is lost. A server that is busy still confirms, so this cuts no slow
    /// answer.
    pub lost: Duration,
    /// The connection is there and nothing of the answer (or of the rest of it) has come.
    pub silent: Duration,
    /// [`Timeouts::silent`] for a request the server says nothing during
    /// ([`says_nothing_meanwhile`]).
    pub patient: Duration,
}

impl Default for Timeouts {
    fn default() -> Self {
        Timeouts {
            connect: Duration::from_secs(10),
            lost: Duration::from_secs(30),
            silent: Duration::from_secs(60),
            patient: Duration::from_secs(900),
        }
    }
}

/// Requests the server answers only when all the work is done, which can take minutes: reading an
/// import, asking the banks or the price provider one after another, asking the AI about each
/// transaction, waiting for Plaid, sending the pending events to each receiver.
fn says_nothing_meanwhile(path_and_query: &str) -> bool {
    let path = path_and_query.split('?').next().unwrap_or_default();
    path.starts_with("/import/")
        || path == "/categorize/ask"
        || path.starts_with("/config/ai/")
        || path.starts_with("/plaid/")
        || path == "/prices/fetch"
        || path == "/webhooks/deliver"
        || (path.starts_with("/connections")
            && ["/sync", "/backfill", "/refetch"]
                .iter()
                .any(|work| path.ends_with(work)))
}

#[derive(Clone)]
pub struct Server {
    pub base: Url,
    pub trust: Trust,
    client: reqwest::Client,
    /// For [`says_nothing_meanwhile`]: reqwest has the silence limit on the client only.
    patient: reqwest::Client,
    probe: PinProbe,
    /// System trust's authorities, for the live socket's own TLS connection.
    roots: Option<rustls::RootCertStore>,
}

/// RFC 8414 metadata with Purser's version fields (server `oauth.ServerMetadata`).
#[derive(Clone, Debug, Deserialize)]
pub struct Metadata {
    pub issuer: String,
    pub authorization_endpoint: Url,
    pub token_endpoint: Url,
    #[serde(default)]
    pub revocation_endpoint: Option<Url>,
    #[serde(default)]
    pub code_challenge_methods_supported: Vec<String>,
    #[serde(default)]
    pub purser_version: Option<String>,
    #[serde(default)]
    pub purser_oldest_client_version: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Tokens {
    pub access_token: String,
    pub refresh_token: String,
    pub expires_in: u64,
}

#[derive(Deserialize)]
struct OAuthErrorBody {
    error: String,
    #[serde(default)]
    error_description: Option<String>,
}

/// The first `rustls::Error` in an error's chain (reqwest → hyper → io::Error → rustls).
fn find_rustls<'a>(err: &'a (dyn std::error::Error + 'static)) -> Option<&'a rustls::Error> {
    let mut cur: Option<&'a (dyn std::error::Error + 'static)> = Some(err);
    while let Some(e) = cur {
        if let Some(r) = e.downcast_ref::<rustls::Error>() {
            return Some(r);
        }
        if let Some(io) = e.downcast_ref::<std::io::Error>()
            && let Some(inner) = io.get_ref()
            && let Some(r) = find_rustls(inner)
        {
            return Some(r);
        }
        cur = e.source();
    }
    None
}

fn tls_config(
    trust: Trust,
    probe: &PinProbe,
    roots: Option<&rustls::RootCertStore>,
) -> NetResult<rustls::ClientConfig> {
    match trust {
        Trust::PurserCa(pin) => crate::tls::pinned_config_with_probe(pin, probe.clone()),
        Trust::System => {
            crate::tls::system_config(roots.cloned().unwrap_or_else(rustls::RootCertStore::empty))
        }
    }
    .map_err(|e| NetError::Other(e.to_string()))
}

impl Server {
    pub fn new(link: &ConnectLink) -> NetResult<Self> {
        let roots = match link.trust {
            Trust::System => Some(crate::tls::system_roots().map_err(NetError::Other)?),
            Trust::PurserCa(_) => None,
        };
        Self::with_roots(link, roots)
    }

    /// As [`Server::new`], with the authorities system trust uses given (the tests' own).
    pub fn with_roots(link: &ConnectLink, roots: Option<rustls::RootCertStore>) -> NetResult<Self> {
        Self::with_timeouts(link, roots, Timeouts::default())
    }

    /// As [`Server::with_roots`], waiting this long (the tests' own are short).
    pub fn with_timeouts(
        link: &ConnectLink,
        roots: Option<rustls::RootCertStore>,
        timeouts: Timeouts,
    ) -> NetResult<Self> {
        let probe = PinProbe::default();
        let roots = match link.trust {
            Trust::System => Some(roots.unwrap_or_else(rustls::RootCertStore::empty)),
            Trust::PurserCa(_) => None,
        };
        let tls = tls_config(link.trust, &probe, roots.as_ref())?;
        let client = |silent: Duration| {
            reqwest::Client::builder()
                .use_preconfigured_tls(tls.clone())
                .https_only(true)
                // Redirects could leave the server; the API does not use them.
                .redirect(reqwest::redirect::Policy::none())
                .connect_timeout(timeouts.connect)
                // The kernel asks for the sign of life, also while an answer is awaited.
                .tcp_keepalive(timeouts.lost / 2)
                .tcp_keepalive_interval(timeouts.lost / 2)
                .tcp_user_timeout(timeouts.lost)
                .read_timeout(silent)
                .user_agent(USER_AGENT)
                .build()
                .map_err(|e| NetError::Other(e.to_string()))
        };
        let (client, patient) = (client(timeouts.silent)?, client(timeouts.patient)?);
        Ok(Server {
            base: link.server.clone(),
            trust: link.trust,
            client,
            patient,
            probe,
            roots,
        })
    }

    /// The TLS configuration for the live socket: the same trust as every HTTP read (the
    /// pinned CA with the same probe, or the system's authorities), speaking HTTP/1.1 (a
    /// WebSocket upgrade).
    pub fn socket_tls(&self) -> NetResult<std::sync::Arc<rustls::ClientConfig>> {
        let mut config = tls_config(self.trust, &self.probe, self.roots.as_ref())?;
        config.alpn_protocols = vec![b"http/1.1".to_vec()];
        Ok(std::sync::Arc::new(config))
    }

    /// `GET` a read as it is: the status and the body bytes, whatever the status (the live
    /// fallback polls with this and passes errors on as the socket would).
    pub async fn get_raw(
        &self,
        token: &str,
        path: &str,
        query: &[(String, String)],
    ) -> NetResult<(u16, Vec<u8>)> {
        let mut url = self
            .base
            .join(path)
            .map_err(|e| NetError::Other(e.to_string()))?;
        if !query.is_empty() {
            url.query_pairs_mut().extend_pairs(query);
        }
        let resp = self
            .client
            .get(url)
            .bearer_auth(token)
            .send()
            .await
            .map_err(|e| self.failed(e))?;
        let status = resp.status().as_u16();
        Ok((status, self.body(resp).await?))
    }

    /// The whole answer. One that stops on the way is the connection's failure: nothing was wrong
    /// with what the server said.
    async fn body(&self, resp: reqwest::Response) -> NetResult<Vec<u8>> {
        let bytes = resp.bytes().await.map_err(|e| match self.failed(e) {
            NetError::Other(why) => NetError::Unreachable(why),
            known => known,
        })?;
        Ok(bytes.to_vec())
    }

    /// The client for a request to `path_and_query`.
    fn client_for(&self, path_and_query: &str) -> &reqwest::Client {
        if says_nothing_meanwhile(path_and_query) {
            &self.patient
        } else {
            &self.client
        }
    }

    /// Classify a failed request.
    fn failed(&self, e: reqwest::Error) -> NetError {
        if let Trust::PurserCa(pinned) = self.trust
            && let Some(presented) = self.probe.refused()
        {
            return NetError::IdentityChanged {
                pinned,
                presented: presented.first().copied(),
            };
        }
        if let Some(r) = find_rustls(&e) {
            return match r {
                rustls::Error::InvalidCertificate(c) => NetError::Untrusted(format!("{c:?}")),
                other => NetError::Unreachable(format!("TLS: {other}")),
            };
        }
        if e.is_timeout() {
            return NetError::Unreachable("it took too long".into());
        }
        if e.is_connect() || e.is_request() {
            // The innermost cause reads best: "Connection refused (os error 111)".
            let mut cause = e.to_string();
            let mut src = std::error::Error::source(&e);
            while let Some(s) = src {
                cause = s.to_string();
                src = s.source();
            }
            return NetError::Unreachable(cause);
        }
        NetError::Other(e.to_string())
    }

    /// `/.well-known/oauth-authorization-server`, checked: the issuer is the address the app
    /// connected on (RFC 8414 3.3) and every endpoint is on it; PKCE S256 is offered.
    pub async fn discover(&self) -> NetResult<Metadata> {
        let url = self
            .base
            .join("/.well-known/oauth-authorization-server")
            .map_err(|e| NetError::Other(e.to_string()))?;
        let resp = self
            .client
            .get(url)
            .send()
            .await
            .map_err(|e| self.failed(e))?;
        let status = resp.status();
        if !status.is_success() {
            return Err(if status.as_u16() == 404 {
                NetError::Other(
                    "this server does not offer sign-in for Purser apps: check that it is Purser, \
                     and that it is up to date"
                        .into(),
                )
            } else {
                NetError::Status(status.as_u16(), String::new())
            });
        }
        let meta: Metadata = serde_json::from_slice(&self.body(resp).await?)
            .map_err(|_| NetError::Other("this server's answer is not Purser's".into()))?;
        if !crate::auth::same_origin(&meta.issuer, self.base.as_str()) {
            return Err(NetError::Other(another_address(&self.base, &meta.issuer)));
        }
        let endpoints = [
            Some(&meta.authorization_endpoint),
            Some(&meta.token_endpoint),
            meta.revocation_endpoint.as_ref(),
        ];
        for ep in endpoints.into_iter().flatten() {
            if ep.origin() != self.base.origin() {
                return Err(NetError::Other(format!(
                    "the server named an endpoint on another address: {ep}"
                )));
            }
        }
        if !meta.code_challenge_methods_supported.is_empty()
            && !meta
                .code_challenge_methods_supported
                .iter()
                .any(|m| m == "S256")
        {
            return Err(NetError::Other(
                "the server does not offer PKCE S256".into(),
            ));
        }
        Ok(meta)
    }

    async fn token_request(&self, endpoint: &Url, form: &[(&str, &str)]) -> NetResult<Tokens> {
        let resp = self
            .client
            .post(endpoint.clone())
            .form(form)
            .send()
            .await
            .map_err(|e| self.failed(e))?;
        let status = resp.status();
        if status.is_success() {
            return serde_json::from_slice(&self.body(resp).await?)
                .map_err(|e| NetError::Other(format!("the token answer did not read: {e}")));
        }
        let text = resp.text().await.unwrap_or_default();
        match serde_json::from_str::<OAuthErrorBody>(&text) {
            Ok(b) if b.error == "invalid_grant" => Err(NetError::InvalidGrant(
                b.error_description.unwrap_or(b.error),
            )),
            Ok(b) => Err(NetError::Status(
                status.as_u16(),
                format!("{}: {}", b.error, b.error_description.unwrap_or_default()),
            )),
            Err(_) => Err(NetError::Status(
                status.as_u16(),
                text.chars().take(200).collect(),
            )),
        }
    }

    /// `grant_type=authorization_code`.
    pub async fn exchange(
        &self,
        meta: &Metadata,
        code: &str,
        verifier: &str,
        redirect_uri: &str,
    ) -> NetResult<Tokens> {
        self.token_request(
            &meta.token_endpoint,
            &[
                ("grant_type", "authorization_code"),
                ("code", code),
                ("code_verifier", verifier),
                ("redirect_uri", redirect_uri),
                ("client_id", CLIENT_ID),
            ],
        )
        .await
    }

    /// `grant_type=refresh_token`. The caller serializes refreshes (rotation has no grace
    /// window: presenting a spent refresh token revokes the grant).
    pub async fn refresh(&self, meta: &Metadata, refresh_token: &str) -> NetResult<Tokens> {
        self.token_request(
            &meta.token_endpoint,
            &[
                ("grant_type", "refresh_token"),
                ("refresh_token", refresh_token),
                ("client_id", CLIENT_ID),
            ],
        )
        .await
    }

    /// RFC 7009: sign this device out (the whole grant). Best effort.
    pub async fn revoke(&self, meta: &Metadata, token: &str) -> NetResult<()> {
        let Some(ep) = meta.revocation_endpoint.clone() else {
            return Ok(());
        };
        let resp = self
            .client
            .post(ep)
            .form(&[
                ("token", token),
                ("token_type_hint", "refresh_token"),
                ("client_id", CLIENT_ID),
            ])
            .send()
            .await
            .map_err(|e| self.failed(e))?;
        if resp.status().is_success() {
            Ok(())
        } else {
            Err(NetError::Status(resp.status().as_u16(), String::new()))
        }
    }

    /// Send a JSON write (`POST`, `PATCH`) with this access token and return the status and the
    /// body as JSON (`null` when empty), whatever the status: a write's refusal (409 with what
    /// settled a row, 422 with why) is the caller's to read ([`Server::send_json`] turns it into an error). 401 is [`NetError::Unauthorized`].
    pub async fn send_json_status(
        &self,
        token: &str,
        method: reqwest::Method,
        path_and_query: &str,
        body: Option<&serde_json::Value>,
    ) -> NetResult<(u16, serde_json::Value)> {
        let url = self
            .base
            .join(path_and_query)
            .map_err(|e| NetError::Other(e.to_string()))?;
        let mut req = self
            .client_for(path_and_query)
            .request(method, url)
            .bearer_auth(token);
        if let Some(body) = body {
            req = req.json(body);
        }
        let resp = req.send().await.map_err(|e| self.failed(e))?;
        let status = resp.status().as_u16();
        if status == 401 {
            return Err(NetError::Unauthorized);
        }
        let bytes = self.body(resp).await?;
        let json = if bytes.is_empty() {
            serde_json::Value::Null
        } else {
            serde_json::from_slice(&bytes).unwrap_or_else(|_| {
                serde_json::Value::String(
                    String::from_utf8_lossy(&bytes).chars().take(500).collect(),
                )
            })
        };
        Ok((status, json))
    }

    /// `GET` a JSON read with this access token; 401 is [`NetError::Unauthorized`]. A refused
    /// read carries the server's own `detail`, as a write does ([`Server::send_json`]).
    pub async fn get_json<T: for<'de> Deserialize<'de>>(
        &self,
        token: &str,
        path_and_query: &str,
    ) -> NetResult<T> {
        let url = self
            .base
            .join(path_and_query)
            .map_err(|e| NetError::Other(e.to_string()))?;
        let resp = self
            .client
            .get(url)
            .bearer_auth(token)
            .send()
            .await
            .map_err(|e| self.failed(e))?;
        let status = resp.status();
        if status.as_u16() == 401 {
            return Err(NetError::Unauthorized);
        }
        if !status.is_success() {
            let bytes = self.body(resp).await?;
            return Err(refused(
                status,
                &bytes,
                &reqwest::Method::GET,
                path_and_query,
            ));
        }
        serde_json::from_slice(&self.body(resp).await?)
            .map_err(|e| NetError::Other(format!("GET {path_and_query}: {e}")))
    }

    /// `GET` or `POST` with the access token, answering the JSON body (`null` for an empty one).
    /// A refused request carries the server's own `detail`, so the person reads why.
    pub async fn send_json(
        &self,
        token: &str,
        method: reqwest::Method,
        path_and_query: &str,
        body: Option<&serde_json::Value>,
    ) -> NetResult<serde_json::Value> {
        let url = self
            .base
            .join(path_and_query)
            .map_err(|e| NetError::Other(format!("{path_and_query}: {e}")))?;
        let mut req = self
            .client_for(path_and_query)
            .request(method.clone(), url)
            .bearer_auth(token);
        if let Some(b) = body {
            req = req.json(b);
        }
        self.json_response(req, method, path_and_query).await
    }

    /// Quicken SQLite data travels only to the paired server's import endpoints.
    pub(crate) async fn upload_quicken(
        &self,
        token: &str,
        file: &[u8],
        request: &str,
        commit: bool,
    ) -> NetResult<serde_json::Value> {
        let path = if commit {
            "/import/quicken"
        } else {
            "/import/quicken/preview"
        };
        let url = self
            .base
            .join(path)
            .map_err(|e| NetError::Other(e.to_string()))?;
        let (content_type, body) = quicken_form(file, request);
        let req = self
            .client_for(path)
            .post(url)
            .bearer_auth(token)
            .header(reqwest::header::CONTENT_TYPE, content_type)
            .body(body);
        self.json_response(req, reqwest::Method::POST, path).await
    }

    async fn json_response(
        &self,
        req: reqwest::RequestBuilder,
        method: reqwest::Method,
        path_and_query: &str,
    ) -> NetResult<serde_json::Value> {
        let resp = req.send().await.map_err(|e| self.failed(e))?;
        let status = resp.status();
        if status.as_u16() == 401 {
            return Err(NetError::Unauthorized);
        }
        let bytes = self.body(resp).await?;
        if !status.is_success() {
            return Err(refused(status, &bytes, &method, path_and_query));
        }
        if bytes.is_empty() {
            return Ok(serde_json::Value::Null);
        }
        serde_json::from_slice(&bytes)
            .map_err(|e| NetError::Other(format!("{method} {path_and_query}: {e}")))
    }
}

/// An error answer's `detail` as [`NetError::Status`] carries it: its text, or its JSON when the
/// server sent more than text (read with [`crate::kit::notice::server_detail`]).
pub fn error_detail(body: &serde_json::Value) -> Option<String> {
    match body.get("detail")? {
        serde_json::Value::String(s) => Some(s.clone()),
        other => Some(other.to_string()),
    }
}

/// The error for a refused request: the server's `detail`, else which request it was.
fn refused(
    status: reqwest::StatusCode,
    answer: &[u8],
    method: &reqwest::Method,
    path_and_query: &str,
) -> NetError {
    let detail = serde_json::from_slice::<serde_json::Value>(answer)
        .ok()
        .and_then(|v| error_detail(&v))
        .unwrap_or_else(|| format!("{method} {path_and_query}"));
    NetError::Status(status.as_u16(), detail)
}

/// Whether a [`NetError::Status`]'s text only names the request ([`refused`] had no words from
/// the server to carry): "GET /accounts".
pub fn names_the_request(text: &str) -> bool {
    text.split_once(' ').is_some_and(|(method, path)| {
        !method.is_empty()
            && method.bytes().all(|b| b.is_ascii_uppercase())
            && path.starts_with('/')
    })
}

/// The refusal of a server that reports another address than the one this app was given: both
/// addresses, then what decides the part that differs. Purser reports the address each request
/// reached it at: the scheme it was asked over (a proxy's `X-Forwarded-Proto`, only from a proxy
/// that `FORWARDED_ALLOW_IPS` names) and the request's `Host`. Its public address
/// (`PURSER_PUBLIC_URL`) and its allowed hosts have no part in it, so the hint names neither.
fn another_address(given: &Url, reported: &str) -> String {
    let compared = format!(
        "the server calls itself {reported}, not {}",
        given.origin().ascii_serialization()
    );
    let Ok(said) = Url::parse(reported) else {
        return compared;
    };
    let scheme = said.scheme() != given.scheme();
    // The default port goes with the scheme, so leaving it out both times is the same port.
    let host = said.host() != given.host()
        || (said.port() != given.port()
            && said.port_or_known_default() != given.port_or_known_default());
    let check = match (scheme, host) {
        (true, false) => {
            "sends X-Forwarded-Proto, and that FORWARDED_ALLOW_IPS on the server names that proxy"
        }
        (false, true) => "passes on the Host header unchanged, with its port",
        (true, true) => {
            "sends X-Forwarded-Proto and passes on the Host header unchanged, with its port, and \
             that FORWARDED_ALLOW_IPS on the server names that proxy"
        }
        (false, false) => return compared,
    };
    format!("{compared}: check that the proxy in front of Purser {check}")
}

/// Neither the local path nor the original file name is part of the upload.
fn quicken_form(file: &[u8], request: &str) -> (String, Vec<u8>) {
    let boundary = format!("purser-{:032x}", rand::random::<u128>());
    let mut bytes=format!("--{boundary}\r\nContent-Disposition: form-data; name=\"request\"\r\n\r\n{request}\r\n--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"data\"\r\nContent-Type: application/octet-stream\r\n\r\n").into_bytes();
    bytes.reserve(file.len() + boundary.len() + 8);
    bytes.extend_from_slice(file);
    bytes.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    (format!("multipart/form-data; boundary={boundary}"), bytes)
}

#[cfg(test)]
mod import_tests {
    #[test]
    fn quicken_form_preserves_binary_bytes_and_json() {
        let file = b"SQLite format 3\0\xff\r\n";
        let (kind, body) = super::quicken_form(file, "{}");
        let boundary = kind.split_once("boundary=").unwrap().1;
        assert!(body.starts_with(format!("--{boundary}\r\nContent-Disposition: form-data; name=\"request\"\r\n\r\n{{}}\r\n").as_bytes()));
        let mut suffix = file.to_vec();
        suffix.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
        assert!(body.ends_with(&suffix));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_default_port_goes_with_its_scheme() {
        let hint = |given: &str, reported| another_address(&Url::parse(given).unwrap(), reported);
        let (host, scheme) = ("Host header", "FORWARDED_ALLOW_IPS");
        for (given, reported, names) in [
            (
                "https://purser.example.com",
                "http://purser.example.com",
                [false, true],
            ),
            (
                "https://purser.example.com",
                "http://purser.example.com:443",
                [false, true],
            ),
            (
                "https://purser.example.com:5000",
                "http://purser.example.com:5000",
                [false, true],
            ),
            (
                "https://purser.example.com",
                "http://purser.example.com:8000",
                [true, true],
            ),
            (
                "https://purser.example.com:5000",
                "https://purser.example.com",
                [true, false],
            ),
        ] {
            let said = hint(given, reported);
            assert_eq!(
                [said.contains(host), said.contains(scheme)],
                names,
                "{said}"
            );
        }
    }
}
