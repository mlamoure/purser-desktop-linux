//! Connecting and signing in (DESIGN.md §3), the parts with no network and no UI: the connection
//! link or a pasted address, the device name, PKCE S256, the authorize URL and the loopback
//! redirect. The browser is opened through the OpenURI portal by the caller.
//!
//! Server side: purser #1330 (OAuth grants: `/.well-known/oauth-authorization-server`,
//! `/oauth/authorize`, `/oauth/token`, `/oauth/revoke`) and #1332 (Purser's own certificate
//! authority and the "Connect a device" link).

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use rand::RngCore as _;
use sha2::{Digest as _, Sha256};
use std::io::{BufRead as _, BufReader, Write as _};
use std::net::{TcpListener, TcpStream};
use std::time::Duration;
use url::Url;

/// The pre-registered public client (server `grants.CLIENTS`).
pub const CLIENT_ID: &str = "purser-linux";

/// How the app trusts a server's certificate (DESIGN.md §3, L12).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trust {
    /// Purser's own certificate authority, pinned by the SHA-256 of its certificate (DER).
    PurserCa([u8; 32]),
    /// The system's trusted authorities: a server with a publicly trusted certificate.
    System,
}

/// A server to connect to: from a `purser://connect` link or a pasted `https://` address.
///
/// `purser://connect?url=https://host:8443&fp=sha256:<hex>` pins Purser's CA;
/// `purser://connect?url=https://host&trust=system` (and a bare address) use system trust.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConnectLink {
    /// The server's origin (scheme, host, port), as the person connects to it. It is also the
    /// OAuth issuer and the key the grant is stored under.
    pub server: Url,
    pub trust: Trust,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LinkError {
    Empty,
    NotAConnectLink,
    NoServer,
    PlainHttp,
    BadFingerprint,
}

impl std::fmt::Display for LinkError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            LinkError::Empty => "Paste the connection link from Purser, or your server's address.",
            LinkError::NotAConnectLink => {
                "That is not a Purser connection link or a server address."
            }
            LinkError::NoServer => "The link does not name a server address.",
            LinkError::PlainHttp => {
                "Purser for Linux connects over HTTPS only, never plain http://, on any network. \
                 In Purser, open Settings → Agents & API → Signed-in devices → Connect a device and use that \
                 link: it has Purser's HTTPS address."
            }
            LinkError::BadFingerprint => {
                "The link's certificate fingerprint is damaged (it should be sha256: and 64 hex \
                 digits). Copy the link again."
            }
        })
    }
}

impl std::error::Error for LinkError {}

impl ConnectLink {
    /// A `purser://connect` link.
    pub fn parse(link: &str) -> Result<Self, LinkError> {
        let url = Url::parse(link.trim()).map_err(|_| LinkError::NotAConnectLink)?;
        if url.scheme() != "purser" || url.host_str() != Some("connect") {
            return Err(LinkError::NotAConnectLink);
        }
        let mut server = None;
        let mut fp = None;
        for (k, v) in url.query_pairs() {
            match k.as_ref() {
                "url" => server = Some(v.into_owned()),
                "fp" => fp = Some(v.into_owned()),
                // `trust=system` says what no `fp` also means.
                _ => {}
            }
        }
        let server = origin(&server.ok_or(LinkError::NoServer)?)?;
        let trust = match fp {
            Some(f) => Trust::PurserCa(parse_fingerprint(&f)?),
            None => Trust::System,
        };
        Ok(ConnectLink { server, trust })
    }

    /// What the person pasted or typed: a `purser://connect` link, an `https://` address, or a
    /// bare `host[:port]` (taken as `https://`). An address uses system trust: only a link
    /// carries Purser's CA fingerprint.
    pub fn parse_input(input: &str) -> Result<Self, LinkError> {
        let s = input.trim();
        if s.is_empty() {
            return Err(LinkError::Empty);
        }
        if s.starts_with("purser:") {
            return Self::parse(s);
        }
        let lower = s.to_ascii_lowercase();
        let with_scheme = if lower.starts_with("https://") || lower.starts_with("http://") {
            s.to_string()
        } else if s.contains("://") {
            return Err(LinkError::NotAConnectLink);
        } else {
            format!("https://{s}")
        };
        Ok(ConnectLink {
            server: origin(&with_scheme)?,
            trust: Trust::System,
        })
    }

    /// `host` or `host:port` (the port only when it is not 443), for the status line.
    pub fn host_line(&self) -> String {
        host_line(&self.server)
    }
}

/// The origin of an `https://` URL (path, query and fragment dropped); `http://` refused.
fn origin(s: &str) -> Result<Url, LinkError> {
    let url = Url::parse(s.trim()).map_err(|_| LinkError::NoServer)?;
    match url.scheme() {
        "https" => {}
        "http" => return Err(LinkError::PlainHttp),
        _ => return Err(LinkError::NotAConnectLink),
    }
    if url.host_str().is_none_or(str::is_empty)
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err(LinkError::NoServer);
    }
    Url::parse(&url.origin().ascii_serialization()).map_err(|_| LinkError::NoServer)
}

/// `host` or `host:port` (the port only when it is not 443).
pub fn host_line(url: &Url) -> String {
    match (url.host_str(), url.port()) {
        (Some(h), Some(p)) if p != 443 => format!("{h}:{p}"),
        (Some(h), _) => h.to_string(),
        _ => url.to_string(),
    }
}

/// `sha256:<64 hex digits>`, as the server prints it (colons between bytes are tolerated).
pub fn parse_fingerprint(s: &str) -> Result<[u8; 32], LinkError> {
    let hex = s
        .trim()
        .strip_prefix("sha256:")
        .ok_or(LinkError::BadFingerprint)?;
    let hex: String = hex.chars().filter(|c| *c != ':').collect();
    if hex.len() != 64 || !hex.is_ascii() {
        return Err(LinkError::BadFingerprint);
    }
    let mut out = [0u8; 32];
    for (i, byte) in out.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16)
            .map_err(|_| LinkError::BadFingerprint)?;
    }
    Ok(out)
}

/// `sha256:<lowercase hex>`, exactly as `purser admin connect-link` and the server's log line
/// `https port ready authority=…` print it, so the person can compare them character by
/// character.
pub fn format_fingerprint(fp: &[u8; 32]) -> String {
    format!("sha256:{}", crate::tls::fingerprint_hex(fp))
}

/// The fingerprint in groups of four for reading aloud and comparing by eye; the screen shows
/// [`format_fingerprint`] and gives this to assistive technology.
pub fn spoken_fingerprint(fp: &[u8; 32]) -> String {
    let hex = crate::tls::fingerprint_hex(fp);
    let groups: Vec<&str> = (0..hex.len()).step_by(4).map(|i| &hex[i..i + 4]).collect();
    format!("sha256 {}", groups.join(" "))
}

/// The default device name: the computer's host name (DESIGN.md §3), else "Linux computer".
pub fn default_device_name() -> String {
    std::fs::read_to_string("/proc/sys/kernel/hostname")
        .or_else(|_| std::fs::read_to_string("/etc/hostname"))
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty() && s != "localhost")
        .unwrap_or_else(|| "Linux computer".into())
}

/// A device name as the server stores it: control characters dropped, whitespace collapsed, at
/// most 100 characters, never empty (server `grants.clean_device_name`).
pub fn clean_device_name(name: &str) -> String {
    let text: String = name
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let text: String = text
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(100)
        .collect();
    let text = text.trim().to_string();
    if text.is_empty() {
        default_device_name()
    } else {
        text
    }
}

/// PKCE (RFC 7636) verifier, its S256 challenge, and the `state` value.
#[derive(Clone, Debug)]
pub struct Pkce {
    pub verifier: String,
    pub challenge: String,
    pub state: String,
}

impl Pkce {
    pub fn new() -> Self {
        let mut rng = rand::rng();
        let mut v = [0u8; 32];
        rng.fill_bytes(&mut v);
        let mut s = [0u8; 16];
        rng.fill_bytes(&mut s);
        let verifier = URL_SAFE_NO_PAD.encode(v);
        Pkce {
            challenge: s256(&verifier),
            verifier,
            state: URL_SAFE_NO_PAD.encode(s),
        }
    }
}

impl Default for Pkce {
    fn default() -> Self {
        Self::new()
    }
}

pub fn s256(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

/// The browser's sign-in address: authorization code, PKCE S256, `state`, the loopback
/// redirect and the device name (shown on the consent line and in Signed-in devices).
pub fn authorize_url(
    authorization_endpoint: &Url,
    redirect_uri: &str,
    pkce: &Pkce,
    device_name: &str,
) -> Url {
    let mut url = authorization_endpoint.clone();
    url.query_pairs_mut()
        .append_pair("response_type", "code")
        .append_pair("client_id", CLIENT_ID)
        .append_pair("redirect_uri", redirect_uri)
        .append_pair("code_challenge", &pkce.challenge)
        .append_pair("code_challenge_method", "S256")
        .append_pair("state", &pkce.state)
        .append_pair("device_name", device_name);
    url
}

#[derive(Debug, PartialEq, Eq)]
pub enum Callback {
    Code(String),
    /// `error` (and its description, when the server gave one).
    Denied(String),
}

/// Parse the request line of the loopback redirect (`GET /callback?code=..&state=..&iss=..
/// HTTP/1.1`), checking `state` and, when the server sends it, `iss` (RFC 9207: the code comes
/// from the server the app connected to, not from another one the browser was sent to).
pub fn parse_callback(
    request_line: &str,
    expected_state: &str,
    expected_issuer: &str,
) -> Result<Callback, String> {
    let target = request_line
        .split_whitespace()
        .nth(1)
        .ok_or("malformed request line")?;
    let url = Url::parse(&format!("http://127.0.0.1{target}")).map_err(|e| e.to_string())?;
    if url.path() != "/callback" {
        return Err(format!("unexpected path {}", url.path()));
    }
    let q: std::collections::HashMap<_, _> = url.query_pairs().into_owned().collect();
    if q.get("state").map(String::as_str) != Some(expected_state) {
        return Err("state does not match: possible forged redirect".into());
    }
    if let Some(iss) = q.get("iss")
        && !same_origin(iss, expected_issuer)
    {
        return Err(format!(
            "the sign-in came back from {iss}, not from {expected_issuer}"
        ));
    }
    if let Some(err) = q.get("error") {
        let why = q
            .get("error_description")
            .map(|d| format!("{err}: {d}"))
            .unwrap_or_else(|| err.clone());
        return Ok(Callback::Denied(why));
    }
    q.get("code")
        .cloned()
        .map(Callback::Code)
        .ok_or_else(|| "no code in redirect".into())
}

/// Whether two URLs name the same origin (scheme, host and port, default ports folded).
pub fn same_origin(a: &str, b: &str) -> bool {
    match (Url::parse(a), Url::parse(b)) {
        (Ok(a), Ok(b)) => a.origin() == b.origin(),
        _ => false,
    }
}

/// A loopback listener on 127.0.0.1, any free port (RFC 8252 7.3).
pub struct Loopback {
    listener: TcpListener,
    pub redirect_uri: String,
}

impl Loopback {
    pub fn bind() -> std::io::Result<Self> {
        let listener = TcpListener::bind(("127.0.0.1", 0))?;
        let port = listener.local_addr()?.port();
        Ok(Loopback {
            listener,
            redirect_uri: format!("http://127.0.0.1:{port}/callback"),
        })
    }

    /// Block until the browser delivers the redirect, `timeout` passes, or `cancelled` says so.
    pub fn wait(
        self,
        expected_state: &str,
        expected_issuer: &str,
        timeout: Duration,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Callback, String> {
        self.listener
            .set_nonblocking(true)
            .map_err(|e| e.to_string())?;
        let deadline = std::time::Instant::now() + timeout;
        loop {
            if cancelled() {
                return Err("cancelled".into());
            }
            match self.listener.accept() {
                Ok((stream, _)) => match handle(stream, expected_state, expected_issuer) {
                    Ok(cb) => return Ok(cb),
                    // A stray request (favicon, probe): answer it and keep waiting.
                    Err(e) => log::warn!("loopback: {e}"),
                },
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    if std::time::Instant::now() > deadline {
                        return Err("timed out waiting for the browser".into());
                    }
                    std::thread::sleep(Duration::from_millis(50));
                }
                Err(e) => return Err(e.to_string()),
            }
        }
    }
}

fn handle(
    stream: TcpStream,
    expected_state: &str,
    expected_issuer: &str,
) -> Result<Callback, String> {
    stream.set_nonblocking(false).map_err(|e| e.to_string())?;
    stream.set_read_timeout(Some(Duration::from_secs(5))).ok();
    let mut reader = BufReader::new(stream.try_clone().map_err(|e| e.to_string())?);
    let mut line = String::new();
    reader.read_line(&mut line).map_err(|e| e.to_string())?;
    let result = parse_callback(&line, expected_state, expected_issuer);
    let (status, body) = match &result {
        Ok(Callback::Code(_)) => (
            "200 OK",
            "Signed in. You can close this tab and return to Purser.",
        ),
        Ok(Callback::Denied(_)) => (
            "200 OK",
            "Sign-in was cancelled. Return to Purser to try again.",
        ),
        Err(_) => ("400 Bad Request", "This is not a Purser sign-in."),
    };
    let mut stream = stream;
    let _ = write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    result
}
