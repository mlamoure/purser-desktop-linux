//! The live socket driver against a local stand-in server, in process: TLS under a pinned test
//! CA, the `/live` WebSocket and plain REST GETs on one port (issue #5). Covers the first `auth`
//! frame, subscribe and answers, reconnecting with the last ETag, `auth_required` and a fresh
//! token, a 4401 close, a refused upgrade (polling over REST) and a read refused as too large.

use futures::{SinkExt as _, StreamExt as _};
use purser_desktop::auth::ConnectLink;
use purser_desktop::live::driver::{self, Command, Event, State};
use purser_desktop::live::protocol;
use purser_desktop::live::registry::Note;
use purser_desktop::net::Server;
use purser_desktop::tls::{fingerprint, fingerprint_hex};
use rcgen::{BasicConstraints, CertificateParams, DnType, IsCa, Issuer, KeyPair, KeyUsagePurpose};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt as _, AsyncWrite, AsyncWriteExt as _, ReadBuf};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::protocol::CloseFrame;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;

/// What the test tells a connection to do.
enum Act {
    Send(serde_json::Value),
    Close(u16),
}

/// One accepted socket: the frames the app sent, and a way to answer.
struct Conn {
    from_app: async_channel::Receiver<serde_json::Value>,
    to_app: async_channel::Sender<Act>,
}

impl Conn {
    async fn recv(&self) -> serde_json::Value {
        tokio::time::timeout(Duration::from_secs(10), self.from_app.recv())
            .await
            .expect("a frame from the app in time")
            .expect("connection open")
    }
    async fn send(&self, v: serde_json::Value) {
        self.to_app.send(Act::Send(v)).await.unwrap();
    }
    async fn close(&self, code: u16) {
        self.to_app.send(Act::Close(code)).await.unwrap();
    }
}

struct Stand {
    link: ConnectLink,
    conns: async_channel::Receiver<Conn>,
    refuse_upgrade: Arc<AtomicBool>,
    /// Refuse it the way an old proxy does: an HTTP/1.0 answer.
    http10: Arc<AtomicBool>,
    /// Every plain GET's request target.
    gets: Arc<Mutex<Vec<String>>>,
}

impl Stand {
    async fn conn(&self) -> Conn {
        tokio::time::timeout(Duration::from_secs(10), self.conns.recv())
            .await
            .expect("the app connects in time")
            .unwrap()
    }
}

/// A stream that replays the request head already read, then the rest.
struct Prefixed<S> {
    head: Vec<u8>,
    pos: usize,
    inner: S,
}

impl<S: AsyncRead + Unpin> AsyncRead for Prefixed<S> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        if self.pos < self.head.len() {
            let n = (self.head.len() - self.pos).min(buf.remaining());
            let start = self.pos;
            buf.put_slice(&self.head[start..start + n]);
            self.pos += n;
            return Poll::Ready(Ok(()));
        }
        Pin::new(&mut self.inner).poll_read(cx, buf)
    }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for Prefixed<S> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        Pin::new(&mut self.inner).poll_write(cx, buf)
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.inner).poll_flush(cx)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.inner).poll_shutdown(cx)
    }
}

async fn stand_in() -> Stand {
    // A throwaway CA and a leaf for localhost.
    let mut p = CertificateParams::new(Vec::<String>::new()).unwrap();
    p.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    p.distinguished_name
        .push(DnType::CommonName, "Purser test CA (synthetic)");
    p.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign];
    let ca_key = KeyPair::generate().unwrap();
    let ca_der = p.self_signed(&ca_key).unwrap().der().clone();
    let issuer = Issuer::new(p, ca_key);
    let leaf_key = KeyPair::generate().unwrap();
    let leaf = CertificateParams::new(vec!["localhost".to_string()])
        .unwrap()
        .signed_by(&leaf_key, &issuer)
        .unwrap()
        .der()
        .clone();
    let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(leaf_key.serialize_der()));
    let provider = purser_desktop::tls::provider();
    let config = rustls::ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![leaf, CertificateDer::from(ca_der.to_vec())], key)
        .unwrap();
    let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(config));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let link = ConnectLink::parse(&format!(
        "purser://connect?url=https://localhost:{port}&fp=sha256:{}",
        fingerprint_hex(&fingerprint(ca_der.as_ref()))
    ))
    .unwrap();
    let (conn_tx, conns) = async_channel::unbounded();
    let refuse_upgrade = Arc::new(AtomicBool::new(false));
    let http10 = Arc::new(AtomicBool::new(false));
    let gets = Arc::new(Mutex::new(Vec::new()));
    let (refuse, seen, old) = (refuse_upgrade.clone(), gets.clone(), http10.clone());
    tokio::spawn(async move {
        loop {
            let Ok((tcp, _)) = listener.accept().await else {
                return;
            };
            let (acceptor, conn_tx, refuse, seen, old) = (
                acceptor.clone(),
                conn_tx.clone(),
                refuse.clone(),
                seen.clone(),
                old.clone(),
            );
            tokio::spawn(async move {
                let Ok(mut tls) = acceptor.accept(tcp).await else {
                    return;
                };
                let mut head = Vec::new();
                let mut byte = [0u8; 1];
                while !head.ends_with(b"\r\n\r\n") {
                    if tls.read(&mut byte).await.unwrap_or(0) == 0 {
                        return;
                    }
                    head.push(byte[0]);
                }
                let text = String::from_utf8_lossy(&head).to_string();
                let target = text.split_whitespace().nth(1).unwrap_or("").to_string();
                let upgrade = text.to_ascii_lowercase().contains("upgrade: websocket");
                if !upgrade || refuse.load(Ordering::SeqCst) {
                    if !upgrade {
                        seen.lock().unwrap().push(target.clone());
                    }
                    // A proxy that refuses the upgrade answers like this; a REST read gets JSON.
                    let (status, body) = if upgrade {
                        ("400 Bad Request", "{\"detail\":\"no upgrade\"}".to_string())
                    } else {
                        (
                            "200 OK",
                            format!("{{\"items\":[],\"total\":0,\"read\":\"{target}\"}}"),
                        )
                    };
                    let version = if upgrade && old.load(Ordering::SeqCst) {
                        "1.0"
                    } else {
                        "1.1"
                    };
                    let resp = format!(
                        "HTTP/{version} {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = tls.write_all(resp.as_bytes()).await;
                    let _ = tls.shutdown().await;
                    return;
                }
                let stream = Prefixed {
                    head,
                    pos: 0,
                    inner: tls,
                };
                let Ok(mut ws) = tokio_tungstenite::accept_async(stream).await else {
                    return;
                };
                let (from_tx, from_app) = async_channel::unbounded();
                let (to_app, acts) = async_channel::unbounded();
                conn_tx.send(Conn { from_app, to_app }).await.unwrap();
                loop {
                    tokio::select! {
                        m = ws.next() => match m {
                            Some(Ok(Message::Text(t))) => {
                                let _ = from_tx.send(serde_json::from_str(t.as_str()).unwrap()).await;
                            }
                            Some(Ok(_)) => {}
                            _ => return,
                        },
                        a = acts.recv() => match a {
                            Ok(Act::Send(v)) => { let _ = ws.send(Message::text(v.to_string())).await; }
                            Ok(Act::Close(code)) => {
                                let _ = ws.close(Some(CloseFrame { code: CloseCode::from(code), reason: "".into() })).await;
                                // Drain until the app answers the close.
                                while let Some(Ok(_)) = ws.next().await {}
                                return;
                            }
                            Err(_) => return,
                        },
                    }
                }
            });
        }
    });
    Stand {
        link,
        conns,
        refuse_upgrade,
        http10,
        gets,
    }
}

struct App {
    commands: async_channel::Sender<Command>,
    events: async_channel::Receiver<Event>,
}

fn start(stand: &Stand, token: &str) -> App {
    let server = Server::new(&stand.link).unwrap();
    let (commands, rx) = async_channel::unbounded();
    let (tx, events) = async_channel::unbounded();
    driver::spawn(server, token.into(), rx, tx);
    App { commands, events }
}

impl App {
    async fn cmd(&self, c: Command) {
        self.commands.send(c).await.unwrap();
    }

    /// The next event matching `pred`, skipping the others (logs, states on the way).
    async fn expect(&self, what: &str, pred: impl Fn(&Event) -> bool) -> Event {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
        loop {
            let e = tokio::time::timeout_at(deadline, self.events.recv())
                .await
                .unwrap_or_else(|_| panic!("timed out waiting for {what}"))
                .unwrap();
            if pred(&e) {
                return e;
            }
        }
    }
}

fn register_query() -> protocol::Query {
    protocol::query(&[
        ("account", "acct-1"),
        ("status", "pending"),
        ("status", "posted"),
        ("limit", "200"),
    ])
}

async fn open(stand: &Stand, app: &App, token: &str) -> Conn {
    let conn = stand.conn().await;
    assert_eq!(
        conn.recv().await,
        serde_json::json!({"type": "auth", "token": token}),
        "the first frame is the token"
    );
    conn.send(serde_json::json!({"type": "ready", "protocol": 1, "max_subscriptions": 200, "expires_at": null}))
        .await;
    app.expect("open", |e| *e == Event::State(State::Open))
        .await;
    conn
}

fn is_answer(e: &Event, first: bool, etag: &str) -> bool {
    matches!(e, Event::Note(Note::Answer { answer, first: f }) if *f == first && answer.etag == etag)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn subscribes_answers_and_reconnects_with_the_last_etag() {
    let stand = stand_in().await;
    let app = start(&stand, "token-1");
    app.cmd(Command::Subscribe {
        id: "register-1".into(),
        path: "/transactions".into(),
        query: register_query(),
    })
    .await;
    let conn = open(&stand, &app, "token-1").await;
    let sub = conn.recv().await;
    assert_eq!(sub["type"], "subscribe");
    assert_eq!(sub["id"], "register-1");
    assert_eq!(
        sub["query"]["status"],
        serde_json::json!(["pending", "posted"])
    );
    assert!(sub.get("etag").is_none());

    conn.send(serde_json::json!({"type": "snapshot", "id": "register-1", "etag": "e1", "status": 200, "body": {"items": [], "total": 0}})).await;
    app.expect("the snapshot", |e| is_answer(e, true, "e1"))
        .await;
    conn.send(serde_json::json!({"type": "changed", "entities": [{"type": "transaction", "id": "t9"}], "request_ids": ["r1"]})).await;
    let e = app
        .expect("the row notice", |e| matches!(e, Event::Changed(_)))
        .await;
    assert!(matches!(e, Event::Changed(c) if c.by_agent() && c.transaction_ids().eq(["t9"])));
    conn.send(serde_json::json!({"type": "update", "id": "register-1", "etag": "e2", "status": 200, "body": {"items": [], "total": 1}})).await;
    app.expect("the update", |e| is_answer(e, false, "e2"))
        .await;

    // The server restarts: the app reconnects, authenticates and asks with its last ETag.
    conn.close(1012).await;
    app.expect("reconnecting", |e| {
        matches!(e, Event::State(State::Reconnecting(_)))
    })
    .await;
    let conn = open(&stand, &app, "token-1").await;
    let again = conn.recv().await;
    assert_eq!(again["id"], "register-1");
    assert_eq!(again["etag"], "e2");
    conn.send(serde_json::json!({"type": "unchanged", "id": "register-1", "etag": "e2"}))
        .await;
    app.expect("unchanged", |e| {
        *e == Event::Note(Note::Unchanged {
            id: "register-1".into(),
        })
    })
    .await;

    // Unsubscribing sends the frame.
    app.cmd(Command::Unsubscribe {
        id: "register-1".into(),
    })
    .await;
    assert_eq!(
        conn.recv().await,
        serde_json::json!({"type": "unsubscribe", "id": "register-1"})
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn auth_required_is_answered_with_the_new_token_on_the_same_socket() {
    let stand = stand_in().await;
    let app = start(&stand, "token-1");
    let conn = open(&stand, &app, "token-1").await;
    conn.send(serde_json::json!({"type": "auth_required"}))
        .await;
    app.expect("the token request", |e| *e == Event::TokenNeeded)
        .await;
    app.cmd(Command::SetToken("token-2".into())).await;
    // Sent once the 2-second spacing after the first auth has passed: no auth_too_soon.
    let t = std::time::Instant::now();
    assert_eq!(
        conn.recv().await,
        serde_json::json!({"type": "auth", "token": "token-2"})
    );
    assert!(t.elapsed() < protocol::REAUTH_WINDOW);
    conn.send(serde_json::json!({"type": "ready", "expires_at": null}))
        .await;
    app.expect("re-authenticated", |e| *e == Event::Reauthenticated)
        .await;
    // Same token again within the spacing: nothing is sent.
    app.cmd(Command::SetToken("token-2".into())).await;
    assert!(
        tokio::time::timeout(Duration::from_millis(500), conn.from_app.recv())
            .await
            .is_err()
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_4401_close_waits_for_a_new_token() {
    let stand = stand_in().await;
    let app = start(&stand, "token-1");
    let conn = open(&stand, &app, "token-1").await;
    conn.close(4401).await;
    app.expect("unauthorized", |e| *e == Event::Unauthorized)
        .await;
    // No reconnect with the refused token.
    assert!(
        tokio::time::timeout(Duration::from_millis(1500), stand.conns.recv())
            .await
            .is_err()
    );
    app.cmd(Command::SetToken("token-3".into())).await;
    open(&stand, &app, "token-3").await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_http10_refusal_is_a_refusal_too() {
    let stand = stand_in().await;
    stand.refuse_upgrade.store(true, Ordering::SeqCst);
    stand.http10.store(true, Ordering::SeqCst);
    let app = start(&stand, "token-1");
    app.expect("unavailable", |e| {
        matches!(e, Event::State(State::Unavailable(_)))
    })
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_refused_upgrade_falls_back_to_polling_over_rest() {
    let stand = stand_in().await;
    stand.refuse_upgrade.store(true, Ordering::SeqCst);
    let app = start(&stand, "token-1");
    app.cmd(Command::Subscribe {
        id: "register-1".into(),
        path: "/transactions".into(),
        query: register_query(),
    })
    .await;
    app.expect("unavailable", |e| {
        matches!(e, Event::State(State::Unavailable(_)))
    })
    .await;
    let e = app
        .expect("a polled answer", |e| {
            matches!(e, Event::Note(Note::Answer { first: true, .. }))
        })
        .await;
    let Event::Note(Note::Answer { answer, .. }) = e else {
        unreachable!()
    };
    assert_eq!(answer.status, 200);
    let read = answer.body["read"].as_str().unwrap().to_string();
    assert!(read.starts_with("/transactions?"), "{read}");
    assert!(read.contains("status=pending&status=posted"), "{read}");
    assert!(!read.contains("token"), "never the token in the URL");
    assert!(!stand.gets.lock().unwrap().is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_read_too_large_for_the_socket_is_read_over_rest() {
    let stand = stand_in().await;
    let app = start(&stand, "token-1");
    let conn = open(&stand, &app, "token-1").await;
    app.cmd(Command::Subscribe {
        id: "big-1".into(),
        path: "/transactions".into(),
        query: register_query(),
    })
    .await;
    assert_eq!(conn.recv().await["type"], "subscribe");
    conn.send(serde_json::json!({"type": "error", "id": "big-1", "code": "too_large", "detail": "read it over REST"})).await;
    app.expect(
        "moved to REST",
        |e| matches!(e, Event::Note(Note::MovedToRest { code, .. }) if code == "too_large"),
    )
    .await;
    app.expect("the REST answer", |e| {
        matches!(e, Event::Note(Note::Answer { answer, .. }) if answer.id == "big-1" && answer.status == 200)
    })
    .await;
}
