//! An in-process HTTPS Purser stand-in for the connect and token tests: discovery, the token
//! endpoint with rotation (a spent refresh token revokes the grant, as server #1330 does),
//! revocation, and one bearer read. Synthetic certificates from rcgen, synthetic tokens.

#![allow(dead_code)]

use rcgen::{BasicConstraints, CertificateParams, DnType, IsCa, Issuer, KeyPair, KeyUsagePurpose};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use std::collections::HashSet;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpListener;
use url::Url;

pub struct Ca {
    pub der: CertificateDer<'static>,
    issuer: Issuer<'static, KeyPair>,
}

pub fn ca(name: &str) -> Ca {
    let mut p = CertificateParams::new(Vec::<String>::new()).unwrap();
    p.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    p.distinguished_name.push(DnType::CommonName, name);
    p.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign];
    let key = KeyPair::generate().unwrap();
    let der = p.self_signed(&key).unwrap().der().clone();
    Ca {
        der,
        issuer: Issuer::new(p, key),
    }
}

impl Ca {
    pub fn fingerprint(&self) -> [u8; 32] {
        purser_desktop::tls::fingerprint(self.der.as_ref())
    }

    pub fn roots(&self) -> rustls::RootCertStore {
        let mut r = rustls::RootCertStore::empty();
        r.add(self.der.clone()).unwrap();
        r
    }

    fn leaf(&self, host: &str) -> (CertificateDer<'static>, PrivateKeyDer<'static>) {
        let p = CertificateParams::new(vec![host.to_string()]).unwrap();
        let key = KeyPair::generate().unwrap();
        let der = p.signed_by(&key, &self.issuer).unwrap().der().clone();
        (
            der,
            PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key.serialize_der())),
        )
    }
}

#[derive(Default)]
pub struct State {
    pub family: String,
    pub refresh_current: String,
    pub refresh_seen: Vec<String>,
    pub access_valid: HashSet<String>,
    pub revoked: bool,
    pub refresh_calls: u32,
    pub reuse_detected: bool,
    pub revoke_calls: u32,
    pub reads: u32,
    pub expires_in: u64,
    /// The issuer discovery reports (defaults to the server's own address).
    pub issuer: Option<String>,
    /// A status discovery answers with in place of the metadata.
    pub discovery_status: Option<&'static str>,
    pub purser_version: Option<String>,
    serial: u32,
}

pub struct Mock {
    pub base: Url,
    pub ca: Ca,
    pub state: Arc<Mutex<State>>,
}

impl State {
    fn mint(&mut self) -> serde_json::Value {
        self.serial += 1;
        let access = format!("access-{}", self.serial);
        let refresh = format!("purser_rt_{}.secret-{}", self.family, self.serial);
        // A grant has one access token: a refresh replaces it.
        self.access_valid.clear();
        self.access_valid.insert(access.clone());
        self.refresh_current = refresh.clone();
        serde_json::json!({
            "access_token": access, "token_type": "Bearer", "expires_in": self.expires_in,
            "refresh_token": refresh, "scope": "read write",
        })
    }
}

/// Start the stand-in on 127.0.0.1 with a certificate for `localhost` from a fresh CA.
pub async fn start() -> Mock {
    let ca = ca("Synthetic Purser CA");
    let (leaf, key) = ca.leaf("localhost");
    let config = rustls::ServerConfig::builder_with_provider(purser_desktop::tls::provider())
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![leaf, ca.der.clone()], key)
        .unwrap();
    let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(config));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let base = Url::parse(&format!("https://localhost:{port}/")).unwrap();
    let state = Arc::new(Mutex::new(State {
        family: "fam1".into(),
        expires_in: 900,
        ..State::default()
    }));
    let (st, origin) = (state.clone(), base.origin().ascii_serialization());
    tokio::spawn(async move {
        loop {
            let Ok((tcp, _)) = listener.accept().await else {
                return;
            };
            let (acceptor, st, origin) = (acceptor.clone(), st.clone(), origin.clone());
            tokio::spawn(async move {
                let Ok(mut tls) = acceptor.accept(tcp).await else {
                    return;
                };
                let Some((method, path, headers, body)) = read_request(&mut tls).await else {
                    return;
                };
                if slow(&mut tls, &path).await {
                    return;
                }
                let (status, json) = answer(&st, &origin, &method, &path, &headers, &body).await;
                let body = json.to_string();
                let resp = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = tls.write_all(resp.as_bytes()).await;
                let _ = tls.shutdown().await;
            });
        }
    });
    Mock { base, ca, state }
}

/// How often [`slow`] sends the next piece, and how many there are.
pub const PIECE_EVERY: Duration = Duration::from_millis(100);
pub const PIECES: usize = 20;
/// How long [`slow`]'s silent work takes.
pub const WORK: Duration = Duration::from_millis(1200);

/// The paths of the time limits' tests: a server that is slow, or silent, on an open connection.
/// Its computer confirms every byte it gets, as a real one does.
async fn slow<S: tokio::io::AsyncWrite + Unpin>(s: &mut S, path: &str) -> bool {
    let body = serde_json::json!(vec!["a slow answer"; PIECES]).to_string();
    let head = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    match path {
        // Takes the request and says nothing more.
        "/test/silent" => std::future::pending::<()>().await,
        // Stops in the middle of the answer.
        "/test/half" => {
            let part = format!("{head}{}", &body[..body.len() / 2]);
            s.write_all(part.as_bytes()).await.unwrap();
            s.flush().await.unwrap();
            std::future::pending::<()>().await
        }
        // Sends steadily, for longer than the app waits in silence.
        "/test/pieces" => {
            s.write_all(head.as_bytes()).await.unwrap();
            for piece in body.as_bytes().chunks(body.len().div_ceil(PIECES)) {
                if s.write_all(piece).await.is_err() || s.flush().await.is_err() {
                    return true;
                }
                tokio::time::sleep(PIECE_EVERY).await;
            }
        }
        // Works in silence, then answers.
        "/import/csv/preview"
        | "/categorize/ask"
        | "/connections/sync"
        | "/connections/c1/sync"
        | "/connections/c1/refetch"
        | "/prices/fetch"
        | "/plaid/links/l1/poll"
        | "/webhooks/deliver"
        | "/test/work" => {
            tokio::time::sleep(WORK).await;
            let _ = s.write_all(format!("{head}{body}").as_bytes()).await;
        }
        _ => return false,
    }
    let _ = s.shutdown().await;
    true
}

async fn read_request<S: tokio::io::AsyncRead + Unpin>(
    s: &mut S,
) -> Option<(String, String, Vec<(String, String)>, String)> {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    let head_end = loop {
        let n = s.read(&mut chunk).await.ok()?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&chunk[..n]);
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break i + 4;
        }
    };
    let head = String::from_utf8_lossy(&buf[..head_end]).to_string();
    let mut lines = head.split("\r\n");
    let mut first = lines.next()?.split_whitespace();
    let (method, path) = (first.next()?.to_string(), first.next()?.to_string());
    let headers: Vec<(String, String)> = lines
        .filter_map(|l| l.split_once(':'))
        .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_string()))
        .collect();
    let len: usize = headers
        .iter()
        .find(|(k, _)| k == "content-length")
        .and_then(|(_, v)| v.parse().ok())
        .unwrap_or(0);
    while buf.len() < head_end + len {
        let n = s.read(&mut chunk).await.ok()?;
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&chunk[..n]);
    }
    let body = String::from_utf8_lossy(&buf[head_end..]).to_string();
    Some((method, path, headers, body))
}

fn form(body: &str) -> std::collections::HashMap<String, String> {
    url::form_urlencoded::parse(body.as_bytes())
        .into_owned()
        .collect()
}

fn invalid_grant() -> (&'static str, serde_json::Value) {
    (
        "400 Bad Request",
        serde_json::json!({"error": "invalid_grant", "error_description": "the refresh token is invalid, expired or revoked"}),
    )
}

async fn answer(
    st: &Arc<Mutex<State>>,
    origin: &str,
    method: &str,
    path: &str,
    headers: &[(String, String)],
    body: &str,
) -> (&'static str, serde_json::Value) {
    match (method, path) {
        ("GET", "/.well-known/oauth-authorization-server") => {
            let s = st.lock().unwrap();
            if let Some(status) = s.discovery_status {
                return (status, serde_json::json!({"detail": "synthetic"}));
            }
            let iss = s.issuer.clone().unwrap_or_else(|| origin.to_string());
            (
                "200 OK",
                serde_json::json!({
                    "issuer": iss,
                    "authorization_endpoint": format!("{origin}/oauth/authorize"),
                    "token_endpoint": format!("{origin}/oauth/token"),
                    "revocation_endpoint": format!("{origin}/oauth/revoke"),
                    "code_challenge_methods_supported": ["S256"],
                    "purser_version": s.purser_version.clone().unwrap_or_else(|| env!("CARGO_PKG_VERSION").into()),
                    "purser_oldest_client_version": "2026.12.5",
                }),
            )
        }
        ("POST", "/oauth/token") => {
            let f = form(body);
            if f.get("client_id").map(String::as_str) != Some("purser-linux") {
                return (
                    "401 Unauthorized",
                    serde_json::json!({"error": "invalid_client", "error_description": "unknown client_id"}),
                );
            }
            match f.get("grant_type").map(String::as_str) {
                Some("authorization_code") => {
                    let mut s = st.lock().unwrap();
                    if f.get("code").map(String::as_str) != Some("good-code") {
                        return invalid_grant();
                    }
                    ("200 OK", s.mint())
                }
                Some("refresh_token") => {
                    let presented = f.get("refresh_token").cloned().unwrap_or_default();
                    {
                        let mut s = st.lock().unwrap();
                        s.refresh_calls += 1;
                        s.refresh_seen.push(presented.clone());
                    }
                    // A slow refresh widens any window in which a client could race itself.
                    tokio::time::sleep(Duration::from_millis(80)).await;
                    let mut s = st.lock().unwrap();
                    if s.revoked {
                        return invalid_grant();
                    }
                    if presented == s.refresh_current {
                        return ("200 OK", s.mint());
                    }
                    if presented.starts_with(&format!("purser_rt_{}.", s.family)) {
                        // An earlier token again: reuse revokes the grant.
                        s.reuse_detected = true;
                        s.revoked = true;
                        s.access_valid.clear();
                    }
                    invalid_grant()
                }
                _ => (
                    "400 Bad Request",
                    serde_json::json!({"error": "unsupported_grant_type", "error_description": "unsupported grant_type"}),
                ),
            }
        }
        ("POST", "/oauth/revoke") => {
            let mut s = st.lock().unwrap();
            s.revoke_calls += 1;
            s.revoked = true;
            s.access_valid.clear();
            ("200 OK", serde_json::json!({}))
        }
        ("GET", p) if p.starts_with("/accounts") => {
            let mut s = st.lock().unwrap();
            let token = headers
                .iter()
                .find(|(k, _)| k == "authorization")
                .and_then(|(_, v)| v.strip_prefix("Bearer "))
                .unwrap_or("");
            if s.revoked || !s.access_valid.contains(token) {
                return (
                    "401 Unauthorized",
                    serde_json::json!({"detail": "Not authenticated"}),
                );
            }
            s.reads += 1;
            (
                "200 OK",
                serde_json::json!([{"id": "a1", "name": "Everyday Checking", "type": "checking",
                                    "balance": "10.00", "currency": "USD"}]),
            )
        }
        // An administrator's route, on a device whose sign-in may not use the role (the server's
        // decision 420).
        (_, "/config") => (
            "403 Forbidden",
            serde_json::json!({"detail": {"code": "browser_sign_in_required",
                "message": "Use Purser's web app in a browser to approve this action."}}),
        ),
        _ => ("404 Not Found", serde_json::json!({"detail": "Not Found"})),
    }
}
