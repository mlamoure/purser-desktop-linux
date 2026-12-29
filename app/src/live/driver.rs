//! The `/live` socket on the network runtime: connect over the pinned-CA TLS, authenticate with
//! a first `auth` frame, hold the [`Registry`]'s subscriptions, reconnect with the last ETags,
//! and poll over REST every 30 seconds when the socket cannot be opened (DESIGN.md §4).
//!
//! A connection can die without a close (a laptop leaves its network, a VPN stops), and nothing
//! then tells the app. So a socket that has been silent is pinged, and one that stays silent is
//! given up and opened again ([`Timing`]). What counts is any byte from the server, not a whole
//! message: a large answer on a slow line is a sign of life while it arrives.
//!
//! The driver never refreshes a token itself: it asks ([`Event::TokenNeeded`]) and the app
//! answers with [`Command::SetToken`], which also covers a refresh the app made on its own
//! before expiry. A 4401 close stops the socket ([`Event::Unauthorized`]) until a new token
//! arrives.

use super::protocol::{
    self, ANSWER_WITHIN, AUTH_INTERVAL, AfterClose, Backoff, ClientFrame, PING_AFTER,
    POLL_INTERVAL, Query, READY_TIMEOUT, ServerFrame,
};
use super::registry::{Note, Registry};
use crate::net::{NetError, NetResult, Server};
use futures::{SinkExt as _, StreamExt as _};
use std::collections::HashSet;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::sync::mpsc;
use tokio::task::JoinSet;
use tokio::time::Instant;
use tokio_tungstenite::tungstenite::{
    self, Message, error::ProtocolError, protocol::WebSocketConfig,
};

/// What the app asks of the driver.
#[derive(Debug)]
pub enum Command {
    Subscribe {
        id: String,
        path: String,
        query: Query,
    },
    Unsubscribe {
        id: String,
    },
    /// Stop reading it until it is subscribed to again, keeping its last ETag.
    Pause {
        id: String,
    },
    /// A fresh access token: sent in an `auth` frame (no sooner than 2 s after the last one),
    /// or used to reconnect after a 4401.
    SetToken(String),
}

/// The socket's state, for the status line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum State {
    Connecting,
    Open,
    /// The socket dropped; trying again (polling meanwhile).
    Reconnecting(String),
    /// The upgrade was refused (a proxy), or another copy took the socket: polling every 30 s.
    Unavailable(String),
    /// The token was refused (4401); waiting for a new one.
    Unauthorized,
}

/// What the driver tells the app.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    State(State),
    Note(Note),
    /// A read the app holds nothing for could not be made over REST either: a page waiting for
    /// its first answer says so. It is tried again, and an answer replaces this.
    ReadFailed {
        id: String,
        error: NetError,
    },
    Changed(protocol::Changed),
    /// The server asked for the new token (`auth_required`): answer within 30 seconds.
    TokenNeeded,
    /// An `auth` frame was accepted (`ready` after a re-auth); subscriptions carried over.
    Reauthenticated,
    /// Closed with 4401: refresh, or sign in again.
    Unauthorized,
    /// Something worth a line in the app's report (close codes, refusals).
    Log(String, serde_json::Value),
}

/// Why one socket session ended.
enum End {
    Closed(Option<u16>, String),
    Failed(String),
    /// The upgrade was answered with an HTTP status instead of 101.
    Refused(u16),
    /// The app dropped its handle.
    Stopped,
}

/// How a silent socket is noticed.
#[derive(Clone, Copy, Debug)]
pub struct Timing {
    /// Ping once nothing has arrived for this long.
    pub ping_after: Duration,
    /// Give the socket up when nothing has arrived this long after the ping.
    pub answer_within: Duration,
}

impl Default for Timing {
    fn default() -> Self {
        Timing {
            ping_after: PING_AFTER,
            answer_within: ANSWER_WITHIN,
        }
    }
}

/// When the last byte arrived from the server.
#[derive(Clone)]
struct LastHeard(Arc<Mutex<Instant>>);

impl LastHeard {
    fn now() -> Self {
        LastHeard(Arc::new(Mutex::new(Instant::now())))
    }

    fn at(&self) -> Instant {
        *self.0.lock().expect("last heard")
    }
}

/// The connection under the socket, noting when bytes arrive.
struct Heard<S> {
    inner: S,
    last: LastHeard,
}

impl<S: AsyncRead + Unpin> AsyncRead for Heard<S> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        let before = buf.filled().len();
        let read = Pin::new(&mut self.inner).poll_read(cx, buf);
        if buf.filled().len() > before {
            *self.last.0.lock().expect("last heard") = Instant::now();
        }
        read
    }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for Heard<S> {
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

type Socket = tokio_tungstenite::WebSocketStream<
    tokio_rustls::client::TlsStream<Heard<tokio::net::TcpStream>>,
>;

/// Send one message. On a dead connection a send can wait for ever once the buffers are full.
async fn send_in_time(ws: &mut Socket, message: Message, within: Duration) -> Result<(), End> {
    match tokio::time::timeout(within, ws.send(message)).await {
        Err(_) => Err(End::Failed("the server took nothing the app sent".into())),
        Ok(Err(e)) => Err(End::Failed(e.to_string())),
        Ok(Ok(())) => Ok(()),
    }
}

/// REST reads under way at once: enough that one the server is slow with does not hold up the
/// rest, as few as a browser would open.
const READS_AT_ONCE: usize = 6;

/// One read over REST, done: what was asked, and the answer.
struct Polled {
    id: String,
    path: String,
    query: Query,
    result: NetResult<(u16, Vec<u8>)>,
}

/// The reads over REST under way. They run beside the driver, so a read nobody answers holds up
/// neither the socket nor the next try to open it.
struct RestReads {
    tasks: JoinSet<()>,
    /// The reads asked for and not answered yet.
    reading: HashSet<String>,
    done_tx: mpsc::UnboundedSender<Polled>,
    done: mpsc::UnboundedReceiver<Polled>,
}

impl RestReads {
    fn new() -> Self {
        let (done_tx, done) = mpsc::unbounded_channel();
        RestReads {
            tasks: JoinSet::new(),
            reading: HashSet::new(),
            done_tx,
            done,
        }
    }

    /// Make these reads, a few at a time, leaving out those already under way.
    fn start(&mut self, server: &Server, token: &str, mut reads: Vec<(String, String, Query)>) {
        while self.tasks.try_join_next().is_some() {}
        reads.retain(|(id, ..)| self.reading.insert(id.clone()));
        if reads.is_empty() {
            return;
        }
        let (server, token, done) = (server.clone(), token.to_string(), self.done_tx.clone());
        self.tasks.spawn(async move {
            let (server, token, done) = (&server, token.as_str(), &done);
            futures::stream::iter(reads)
                .for_each_concurrent(READS_AT_ONCE, |(id, path, query)| async move {
                    let pairs = protocol::query_pairs(&query);
                    let result = server.get_raw(token, &path, &pairs).await;
                    let _ = done.send(Polled {
                        id,
                        path,
                        query,
                        result,
                    });
                })
                .await;
        });
    }

    /// The next answer. Pending while there is none (this holds a sender, so it never ends).
    async fn next(&mut self) -> Polled {
        let read = self.done.recv().await.expect("a sender is held");
        self.reading.remove(&read.id);
        read
    }
}

struct Driver {
    server: Server,
    token: String,
    registry: Registry,
    commands: async_channel::Receiver<Command>,
    events: async_channel::Sender<Event>,
    last_auth: Option<Instant>,
    /// A token waiting for the 2-second spacing between `auth` frames.
    pending_auth: Option<String>,
    /// When the socket was last open or attempted successfully; polling starts 30 s after.
    down_since: Option<Instant>,
    last_poll: Option<Instant>,
    rest: RestReads,
    timing: Timing,
}

/// Start the driver. It runs until `commands` closes (the app dropped its sender).
pub fn spawn(
    server: Server,
    token: String,
    commands: async_channel::Receiver<Command>,
    events: async_channel::Sender<Event>,
) {
    spawn_with(server, token, commands, events, Timing::default());
}

/// As [`spawn`], noticing a silent socket on this timing (the tests' own is short).
pub fn spawn_with(
    server: Server,
    token: String,
    commands: async_channel::Receiver<Command>,
    events: async_channel::Sender<Event>,
    timing: Timing,
) {
    let driver = Driver {
        server,
        token,
        registry: Registry::default(),
        commands,
        events,
        last_auth: None,
        pending_auth: None,
        down_since: None,
        last_poll: None,
        rest: RestReads::new(),
        timing,
    };
    crate::net::runtime().spawn(driver.run());
}

impl Driver {
    async fn emit(&self, e: Event) {
        let _ = self.events.send(e).await;
    }

    async fn log(&self, what: &str, data: serde_json::Value) {
        self.emit(Event::Log(what.into(), data)).await;
    }

    async fn run(mut self) {
        let mut backoff = Backoff::reconnect();
        let mut evicted = Backoff::evicted();
        loop {
            self.emit(Event::State(State::Connecting)).await;
            let end = self.session(&mut backoff).await;
            self.down_since.get_or_insert_with(Instant::now);
            // The server is up but the socket is not usable (a proxy, eviction): poll at once.
            let mut poll_now = false;
            let wait = match end {
                End::Stopped => return,
                End::Refused(status) => {
                    self.log("live_refused", serde_json::json!({"status": status}))
                        .await;
                    self.emit(Event::State(State::Unavailable(if status == 0 {
                        "the server answered without opening the socket".into()
                    } else {
                        format!("the server answered {status} instead of opening the socket")
                    })))
                    .await;
                    // As the web app: keep trying the socket (1 s doubling to 30 s), polling
                    // meanwhile, so it is back as soon as the proxy lets it through.
                    poll_now = true;
                    backoff.next_delay()
                }
                End::Failed(why) => {
                    self.log("live_failed", serde_json::json!({"error": why}))
                        .await;
                    self.emit(Event::State(State::Reconnecting(why))).await;
                    backoff.next_delay()
                }
                End::Closed(code, reason) => {
                    self.log(
                        "live_closed",
                        serde_json::json!({"code": code, "reason": reason}),
                    )
                    .await;
                    match protocol::after_close(code) {
                        AfterClose::Unauthorized => {
                            self.emit(Event::State(State::Unauthorized)).await;
                            self.emit(Event::Unauthorized).await;
                            match self.wait_for_token().await {
                                Some(()) => continue,
                                None => return,
                            }
                        }
                        AfterClose::Evicted => {
                            self.emit(Event::State(State::Unavailable(
                                "another copy of the app took the live socket".into(),
                            )))
                            .await;
                            poll_now = true;
                            evicted.next_delay()
                        }
                        AfterClose::Rejected => {
                            self.emit(Event::State(State::Reconnecting(format!(
                                "the server refused a message (close {})",
                                code.unwrap_or(0)
                            ))))
                            .await;
                            // Not the network: do not hammer the server with the same frames.
                            backoff.next_delay().max(Duration::from_secs(30))
                        }
                        AfterClose::Reconnect => {
                            self.emit(Event::State(State::Reconnecting(match code {
                                Some(c) => format!("closed ({c})"),
                                None => "connection lost".into(),
                            })))
                            .await;
                            backoff.next_delay()
                        }
                    }
                }
            };
            if !self.wait_polling(wait, poll_now).await {
                return;
            }
        }
    }

    /// After a 4401: hold the subscriptions until the app sends a new token. `None`: stopped.
    async fn wait_for_token(&mut self) -> Option<()> {
        loop {
            match self.commands.recv().await.ok()? {
                Command::SetToken(t) => {
                    self.token = t;
                    self.pending_auth = None;
                    return Some(());
                }
                other => {
                    self.handle_offline(other);
                }
            }
        }
    }

    /// A command while no socket is open: only the registry changes.
    fn handle_offline(&mut self, c: Command) {
        match c {
            Command::Subscribe { id, path, query } => {
                self.registry.subscribe(&id, &path, query);
            }
            Command::Unsubscribe { id } => {
                self.registry.unsubscribe(&id);
            }
            Command::Pause { id } => {
                self.registry.pause(&id);
            }
            Command::SetToken(t) => {
                self.token = t;
                self.pending_auth = None;
            }
        }
    }

    /// When the next fallback poll is due: at most every 30 s; at once when the socket is
    /// refused (`now`), otherwise once it has been down for 30 s (a short drop just reconnects).
    fn next_poll(&self, now: bool) -> Instant {
        let after_last = self.last_poll.map(|t| t + POLL_INTERVAL);
        let start = if now {
            Instant::now()
        } else {
            self.down_since.unwrap_or_else(Instant::now) + POLL_INTERVAL
        };
        after_last.map_or(start, |l| l.max(start))
    }

    /// Wait `delay` with the socket closed, polling every read over REST when due (see
    /// [`Self::next_poll`]). A read a page still waits for does not wait with it: it is read at
    /// once, so the page shows it, or says why not. Returns false when the app stopped the driver.
    async fn wait_polling(&mut self, delay: Duration, poll_now: bool) -> bool {
        let until = Instant::now() + delay;
        self.read_over_rest(self.registry.unanswered());
        loop {
            let next_poll = self.next_poll(poll_now);
            let now = Instant::now();
            if now >= until {
                return true;
            }
            if now >= next_poll {
                self.last_poll = Some(now);
                self.read_over_rest(self.registry.to_poll(false));
                continue;
            }
            tokio::select! {
                c = self.commands.recv() => match c {
                    Ok(c) => {
                        let subscribed = matches!(&c, Command::Subscribe { .. });
                        self.handle_offline(c);
                        if subscribed {
                            // A new view's read: now, not at the next poll.
                            self.read_over_rest(self.registry.unanswered());
                        }
                    }
                    Err(_) => return false,
                },
                read = self.rest.next() => self.on_polled(read).await,
                _ = tokio::time::sleep_until(until.min(next_poll)) => {}
            }
        }
    }

    fn read_over_rest(&mut self, reads: Vec<(String, String, Query)>) {
        self.rest.start(&self.server, &self.token, reads);
    }

    /// Read `id` over REST now: the open socket does not carry it.
    fn read_one(&mut self, id: &str) {
        let mut reads = self.registry.to_poll(true);
        reads.retain(|(i, ..)| i == id);
        self.read_over_rest(reads);
    }

    /// A read over REST is done: pass it on when its body changed.
    async fn on_polled(&mut self, read: Polled) {
        // Dropped, or asked for something else meanwhile.
        if !self
            .registry
            .get(&read.id)
            .is_some_and(|s| s.path == read.path && s.query == read.query)
        {
            return;
        }
        match read.result {
            Ok((status, bytes)) => {
                if let Some(note) = self.registry.polled(&read.id, status, bytes) {
                    self.emit(Event::Note(note)).await;
                }
            }
            Err(error) => {
                self.log(
                    "live_poll_failed",
                    serde_json::json!({"id": read.id, "error": error.to_string()}),
                )
                .await;
                if self.registry.is_unanswered(&read.id) {
                    self.emit(Event::ReadFailed { id: read.id, error }).await;
                }
            }
        }
    }

    async fn connect(&self) -> Result<(Socket, LastHeard), End> {
        let url = protocol::socket_url(&self.server.base)
            .ok_or_else(|| End::Failed("the server address is not https".into()))?;
        let host = url
            .host_str()
            .ok_or_else(|| End::Failed("the server address has no host".into()))?
            .to_string();
        let port = url.port_or_known_default().unwrap_or(443);
        let tcp = tokio::time::timeout(
            Duration::from_secs(10),
            tokio::net::TcpStream::connect((host.as_str(), port)),
        )
        .await
        .map_err(|_| End::Failed("timed out connecting".into()))?
        .map_err(|e| End::Failed(format!("connecting: {e}")))?;
        let _ = tcp.set_nodelay(true);
        let last = LastHeard::now();
        let tcp = Heard {
            inner: tcp,
            last: last.clone(),
        };
        let name = rustls::pki_types::ServerName::try_from(host.clone())
            .map_err(|e| End::Failed(format!("server name: {e}")))?;
        let tls = self
            .server
            .socket_tls()
            .map_err(|e| End::Failed(format!("{e:#}")))?;
        let stream = tokio::time::timeout(
            Duration::from_secs(10),
            tokio_rustls::TlsConnector::from(tls).connect(name, tcp),
        )
        .await
        .map_err(|_| End::Failed("timed out in the TLS handshake".into()))?
        .map_err(|e| End::Failed(format!("TLS: {e}")))?;
        use tungstenite::client::IntoClientRequest as _;
        let mut request = url
            .as_str()
            .into_client_request()
            .map_err(|e| End::Failed(e.to_string()))?;
        request.headers_mut().insert(
            "User-Agent",
            tungstenite::http::HeaderValue::from_static(crate::net::USER_AGENT),
        );
        // Answers can be large (a register page); the server caps one at 8 MiB (`too_large`).
        let config = WebSocketConfig::default().max_message_size(Some(32 << 20));
        match tokio::time::timeout(
            Duration::from_secs(10),
            tokio_tungstenite::client_async_with_config(request, stream, Some(config)),
        )
        .await
        {
            Err(_) => Err(End::Failed("timed out opening the socket".into())),
            Ok(Ok((ws, _))) => Ok((ws, last)),
            Ok(Err(tungstenite::Error::Http(resp))) => Err(End::Refused(resp.status().as_u16())),
            // The server (or a proxy) answered over HTTP but not with a WebSocket upgrade, for
            // example an HTTP/1.0 answer: the socket is refused, not the network down.
            Ok(Err(tungstenite::Error::Protocol(
                ProtocolError::WrongHttpVersion
                | ProtocolError::MissingConnectionUpgradeHeader
                | ProtocolError::MissingUpgradeWebSocketHeader,
            ))) => Err(End::Refused(0)),
            Ok(Err(e)) => Err(End::Failed(e.to_string())),
        }
    }

    /// One socket from connect to close.
    async fn session(&mut self, backoff: &mut Backoff) -> End {
        let (mut ws, last_heard) = match self.connect().await {
            Ok(opened) => opened,
            Err(end) => return end,
        };
        // The first frame is the token (never the URL).
        let within = self.timing.answer_within;
        let auth = Message::text(ClientFrame::Auth { token: &self.token }.to_json());
        if let Err(end) = send_in_time(&mut ws, auth, within).await {
            return end;
        }
        self.last_auth = Some(Instant::now());
        self.pending_auth = None;
        // Wait for `ready`.
        let ready = tokio::time::timeout(READY_TIMEOUT, async {
            loop {
                match ws.next().await {
                    Some(Ok(Message::Text(t))) => {
                        if let Some(f @ ServerFrame::Ready { .. }) = ServerFrame::parse(t.as_str())
                        {
                            return Ok(f);
                        }
                    }
                    Some(Ok(Message::Close(f))) => {
                        return Err(End::Closed(
                            f.as_ref().map(|f| u16::from(f.code)),
                            f.map(|f| f.reason.to_string()).unwrap_or_default(),
                        ));
                    }
                    Some(Ok(_)) => {}
                    Some(Err(e)) => return Err(End::Failed(e.to_string())),
                    None => return Err(End::Closed(None, String::new())),
                }
            }
        })
        .await;
        let ready = match ready {
            Err(_) => return End::Failed("the server did not answer the token".into()),
            Ok(Err(end)) => return end,
            Ok(Ok(f)) => f,
        };
        if let ServerFrame::Ready {
            protocol: Some(p), ..
        } = &ready
            && *p != protocol::PROTOCOL
        {
            self.log("live_protocol", serde_json::json!({"server": p}))
                .await;
        }
        self.registry.apply(&ready);
        self.registry.retry_unavailable();
        backoff.reset();
        self.down_since = None;
        self.emit(Event::State(State::Open)).await;
        for frame in self.registry.resubscribe_all() {
            if let Err(end) = send_in_time(&mut ws, Message::text(frame), within).await {
                return end;
            }
        }
        // The socket answers now; what REST was still reading for it could be older. Refused reads
        // are polled over REST while the socket is open, too.
        let cut = !std::mem::replace(&mut self.rest, RestReads::new())
            .reading
            .is_empty();
        let mut next_poll = Instant::now() + if cut { Duration::ZERO } else { POLL_INTERVAL };
        // When the silent server was pinged.
        let mut pinged: Option<Instant> = None;
        loop {
            let heard = last_heard.at();
            pinged = pinged.filter(|at| heard <= *at);
            let check = match pinged {
                None => heard + self.timing.ping_after,
                Some(at) => at + within,
            };
            let auth_at = self
                .pending_auth
                .as_ref()
                .and(self.last_auth)
                .map(|t| t + AUTH_INTERVAL);
            let far = Instant::now() + Duration::from_secs(3600);
            tokio::select! {
                // The socket first: what has arrived counts before the silence is judged (the
                // computer may have slept through both).
                biased;
                msg = ws.next() => match msg {
                    Some(Ok(Message::Text(t))) => {
                        let Some(frame) = ServerFrame::parse(t.as_str()) else {
                            self.log("live_bad_frame", serde_json::json!({"bytes": t.len()})).await;
                            continue;
                        };
                        let mut send = Vec::new();
                        match &frame {
                            ServerFrame::AuthRequired => self.emit(Event::TokenNeeded).await,
                            ServerFrame::Changed(c) => self.emit(Event::Changed(c.clone())).await,
                            ServerFrame::Ready { .. } => {
                                self.registry.apply(&frame);
                                self.emit(Event::Reauthenticated).await;
                            }
                            ServerFrame::Error { id: None, code, .. } => {
                                // `auth_too_soon`: the token waits for the spacing and goes again.
                                self.log("live_error", serde_json::json!({"code": code})).await;
                            }
                            _ => {
                                let (notes, out) = self.registry.apply(&frame);
                                send = out;
                                for note in notes {
                                    let rest = if let Note::MovedToRest { id, code } = &note {
                                        self.log("live_refused_read", serde_json::json!({"id": id, "code": code})).await;
                                        Some(id.clone())
                                    } else { None };
                                    self.emit(Event::Note(note)).await;
                                    if let Some(id) = rest {
                                        self.read_one(&id);
                                    }
                                }
                            }
                        }
                        for f in send {
                            if let Err(end) = send_in_time(&mut ws, Message::text(f), within).await {
                                return end;
                            }
                        }
                    }
                    Some(Ok(Message::Close(f))) => {
                        return End::Closed(
                            f.as_ref().map(|f| u16::from(f.code)),
                            f.map(|f| f.reason.to_string()).unwrap_or_default(),
                        );
                    }
                    Some(Ok(_)) => {}
                    Some(Err(e)) => return End::Failed(e.to_string()),
                    None => return End::Closed(None, String::new()),
                },
                c = self.commands.recv() => {
                    let Ok(c) = c else {
                        let _ = tokio::time::timeout(within, ws.close(None)).await;
                        return End::Stopped;
                    };
                    let frame = match c {
                        Command::Subscribe { id, path, query } => {
                            let f = self.registry.subscribe(&id, &path, query);
                            if f.is_none() {
                                self.read_one(&id);
                            }
                            f
                        }
                        Command::Unsubscribe { id } => self.registry.unsubscribe(&id),
                        Command::Pause { id } => self.registry.pause(&id),
                        Command::SetToken(t) => {
                            let soon = self.last_auth.is_some_and(|l| l.elapsed() < AUTH_INTERVAL);
                            let same = t == self.token;
                            self.token = t;
                            if same && soon {
                                None
                            } else if soon {
                                self.pending_auth = Some(self.token.clone());
                                None
                            } else {
                                self.last_auth = Some(Instant::now());
                                Some(ClientFrame::Auth { token: &self.token }.to_json())
                            }
                        }
                    };
                    if let Some(f) = frame
                        && let Err(end) = send_in_time(&mut ws, Message::text(f), within).await
                    {
                        return end;
                    }
                }
                _ = tokio::time::sleep_until(auth_at.unwrap_or(far)), if auth_at.is_some() => {
                    self.pending_auth = None;
                    self.last_auth = Some(Instant::now());
                    let f = ClientFrame::Auth { token: &self.token }.to_json();
                    if let Err(end) = send_in_time(&mut ws, Message::text(f), within).await {
                        return end;
                    }
                }
                _ = tokio::time::sleep_until(next_poll) => {
                    self.read_over_rest(self.registry.to_poll(true));
                    next_poll = Instant::now() + POLL_INTERVAL;
                }
                read = self.rest.next() => self.on_polled(read).await,
                _ = tokio::time::sleep_until(check) => {
                    if last_heard.at() > heard {
                        continue;
                    }
                    if pinged.is_some() {
                        return End::Failed("the server stopped answering".into());
                    }
                    let ping = Message::Ping(Default::default());
                    if let Err(end) = send_in_time(&mut ws, ping, within).await {
                        return end;
                    }
                    pinged = Some(Instant::now());
                }
            }
        }
    }
}
