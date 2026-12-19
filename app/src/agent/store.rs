//! The integration's state, one GPUI entity every agent view reads: the agent's presence and
//! queue (summary), the settings, the thread list, the open thread, the change requests being
//! followed (working strip, Request done), and the transaction pins.
//!
//! Every read is watched through [`crate::reads`], so it stays current by the live socket (#5)
//! or by 30-second polling, and every write is the person's own REST call followed by a refresh of
//! the reads it affects. The store never talks to the agent; only to the person's server.

use super::api::{
    self, AgentState, AgentUiConfig, ApiAnchor, Changes, CreateIn, Entry, EntryKind, Mode, ReplyIn,
    SeenIn, Status, Summary, Thread, ThreadItem, View, routes,
};
use super::backend::{HttpBackend, SharedBackend};
use super::fake::FakeServer;
use crate::reads::{self, Body, Watch};
use crate::report;
use crate::shell::state::AppState;
use gpui::{App, AsyncApp, Context, Entity, EventEmitter};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

/// What the store tells the shell and the pages.
#[derive(Clone, Debug, PartialEq)]
pub enum StoreEvent {
    /// Entities changed on the server: rows showing them re-read and glow. `agent` is the
    /// agent's name when a claimed request changed them.
    Changed {
        entities: Vec<(String, String)>,
        agent: Option<String>,
    },
    /// Show the panel (a request was sent, or a card asked for the thread).
    ShowPanel,
}

/// A finished change request, shown as the in-window Request done card (no desktop
/// notification in the beta, L11).
#[derive(Clone, Debug, PartialEq)]
pub struct Completion {
    pub request_id: String,
    pub answer: Entry,
    pub count: u32,
}

/// A change request the person sent and the app follows until its answers are dismissed.
struct Tracked {
    id: String,
    /// Only answers after this entry count (a follow-up tracks its own answer).
    after_seq: i64,
    thread: Option<Thread>,
    changes: Option<Changes>,
    glowed: HashSet<(String, String)>,
    known: HashSet<String>,
    /// Answers whose Request done was announced (once the changes read knows them).
    announced: HashSet<String>,
    dismissed: HashSet<String>,
    completions: Vec<Completion>,
    _watches: Vec<Watch>,
}

/// The working strip's facts for one claimed change request.
#[derive(Clone, Debug, PartialEq)]
pub struct Working {
    pub request_id: String,
    pub first_line: String,
    pub changed: Option<u32>,
}

pub struct AgentStore {
    state: Entity<AppState>,
    backend: Option<SharedBackend>,
    fake: Option<FakeServer>,
    /// The synthetic demo plays the agent itself, a moment after each request.
    scripted: bool,
    pub summary: Option<Summary>,
    pub summary_error: Option<String>,
    pub config: Option<AgentUiConfig>,
    pub threads: Vec<ThreadItem>,
    pub more_threads: bool,
    pub threads_error: Option<String>,
    pub open: Option<String>,
    pub thread: Option<Thread>,
    pub thread_error: Option<String>,
    pub changes: Option<Changes>,
    /// Transaction id → the thread its pin opens.
    pub pins: HashMap<String, String>,
    seen_sent: HashSet<String>,
    tracked: Vec<Tracked>,
    watches: Vec<Watch>,
    open_watches: Vec<Watch>,
    /// The grant the backend was built with (a new sign-in builds a new one).
    grant: Option<Arc<crate::grant::Grant>>,
}

impl EventEmitter<StoreEvent> for AgentStore {}

impl AgentStore {
    pub fn new(state: Entity<AppState>, cx: &mut Context<Self>) -> Self {
        cx.observe(&state, |this, _, cx| this.session_changed(cx))
            .detach();
        cx.observe_global::<reads::Reads>(|this, cx| this.rewatch(cx))
            .detach();
        let mut this = AgentStore {
            state,
            backend: None,
            fake: None,
            scripted: false,
            summary: None,
            summary_error: None,
            config: None,
            threads: Vec::new(),
            more_threads: false,
            threads_error: None,
            open: None,
            thread: None,
            thread_error: None,
            changes: None,
            pins: HashMap::new(),
            seen_sent: HashSet::new(),
            tracked: Vec::new(),
            watches: Vec::new(),
            open_watches: Vec::new(),
            grant: None,
        };
        this.session_changed(cx);
        this
    }

    /// The fake server behind synthetic data (tests play the agent through it).
    pub fn fake(&self) -> Option<&FakeServer> {
        self.fake.as_ref()
    }

    pub fn has_backend(&self) -> bool {
        self.backend.is_some()
    }

    /// The agent's display name: the custom name from Settings, else "Agent".
    pub fn agent_name(&self) -> String {
        if let Some(s) = &self.summary {
            return s.agent.name.clone();
        }
        super::words::agent_name(
            self.config
                .as_ref()
                .map(|c| c.agent_ui_name.as_str())
                .unwrap_or(""),
        )
    }

    pub fn agent_state(&self) -> Option<AgentState> {
        self.summary.as_ref().map(|s| s.agent.state)
    }

    /// Before any agent was heard from, the tools are disabled.
    pub fn never_connected(&self) -> bool {
        self.agent_state() == Some(AgentState::Never)
    }

    /// The agent tools are shown (Settings: show agent tools).
    pub fn enabled(&self) -> bool {
        self.config.as_ref().is_none_or(|c| c.agent_ui_enabled)
    }

    pub fn expire_days(&self) -> u32 {
        self.config.as_ref().map_or(7, |c| c.agent_ui_expire_days)
    }

    pub fn queued(&self) -> u32 {
        self.summary.as_ref().map_or(0, |s| s.queued)
    }

    // ---- the session --------------------------------------------------------------------------------

    fn session_changed(&mut self, cx: &mut Context<Self>) {
        let state = self.state.read(cx);
        let signed_out = state.api.is_none() && !state.session.accounts_loaded;
        if state.config.synthetic {
            if signed_out {
                self.stop(cx);
                return;
            }
            if self.fake.is_none() {
                let fake = FakeServer::new();
                if state.config.synthetic_agent {
                    fake.connect();
                    self.scripted = true;
                }
                self.fake = Some(fake.clone());
                self.start(Arc::new(fake), cx);
            }
            return;
        }
        match state.api.clone() {
            Some(grant) if !self.grant.as_ref().is_some_and(|g| Arc::ptr_eq(g, &grant)) => {
                self.grant = Some(grant.clone());
                self.start(Arc::new(HttpBackend { grant }), cx);
            }
            Some(_) => {}
            None => self.stop(cx),
        }
    }

    fn start(&mut self, backend: SharedBackend, cx: &mut Context<Self>) {
        self.backend = Some(backend.clone());
        // Signed in, the reads ride the live client (#5); the in-memory fake server polls.
        if self.fake.is_some() {
            reads::reset_polling(backend, cx);
        } else {
            let live = reads::LiveReads::new(backend, cx);
            reads::set_source(std::rc::Rc::new(live), cx);
        }
        // reset_polling replaced the Reads global; the observer re-watches. Watch now as well in
        // case the observer runs later than the first render.
        self.rewatch(cx);
    }

    fn stop(&mut self, cx: &mut Context<Self>) {
        if self.backend.is_none() && self.fake.is_none() {
            return;
        }
        self.backend = None;
        self.fake = None;
        self.grant = None;
        self.watches.clear();
        self.open_watches.clear();
        self.tracked.clear();
        self.summary = None;
        self.config = None;
        self.threads.clear();
        self.open = None;
        self.thread = None;
        self.changes = None;
        self.pins.clear();
        cx.notify();
    }

    fn cb(
        &self,
        cx: &mut Context<Self>,
        f: impl Fn(&mut Self, Body, &mut Context<Self>) + 'static,
    ) -> reads::OnBody {
        let this = cx.entity().downgrade();
        let f = Rc::new(f);
        Rc::new(move |body, cx: &mut App| {
            let f = f.clone();
            this.update(cx, |s, cx| f(s, body, cx)).ok();
        })
    }

    /// Watch every read again (a new source, or a new sign-in).
    fn rewatch(&mut self, cx: &mut Context<Self>) {
        if self.backend.is_none() {
            return;
        }
        self.watches.clear();
        let summary = self.cb(cx, |s, b, cx| s.on_summary(b, cx));
        let config = self.cb(cx, |s, b, cx| s.on_config(b, cx));
        let threads = self.cb(cx, |s, b, cx| s.on_threads(b, cx));
        let pins = self.cb(cx, |s, b, cx| s.on_pins(b, cx));
        for (path, cb) in [
            (routes::SUMMARY.to_string(), summary),
            (routes::CONFIG.to_string(), config),
            (routes::threads(api::THREAD_PAGE, None), threads),
            (routes::pins(api::PIN_PAGE, None), pins),
        ] {
            if let Some(w) = reads::watch(&path, cb, cx) {
                self.watches.push(w);
            }
        }
        let open = self.open.clone();
        self.watch_open(open, cx);
        let tracked: Vec<(String, i64)> = self
            .tracked
            .iter()
            .map(|t| (t.id.clone(), t.after_seq))
            .collect();
        for (id, _) in &tracked {
            let w = self.tracked_watches(id, cx);
            if let Some(t) = self.tracked.iter_mut().find(|t| &t.id == id) {
                t._watches = w;
            }
        }
    }

    // ---- reads ----------------------------------------------------------------------------------------

    fn on_summary(&mut self, body: Body, cx: &mut Context<Self>) {
        match body
            .and_then(|b| api::decode::<Summary>(routes::SUMMARY, b).map_err(|e| e.to_string()))
        {
            Ok(s) => {
                if self.summary.as_ref() != Some(&s) {
                    report::event(
                        cx,
                        "agent_summary",
                        serde_json::json!({
                            "state": format!("{:?}", s.agent.state).to_lowercase(),
                            "queued": s.queued, "claimed": s.claimed,
                            "answered_unseen": s.answered_unseen, "name": s.agent.name,
                        }),
                    );
                }
                self.summary = Some(s);
                self.summary_error = None;
            }
            Err(e) => self.summary_error = Some(e),
        }
        cx.notify();
    }

    fn on_config(&mut self, body: Body, cx: &mut Context<Self>) {
        if let Ok(c) = body.and_then(|b| {
            api::decode::<AgentUiConfig>(routes::CONFIG, b).map_err(|e| e.to_string())
        }) {
            self.config = Some(c);
            cx.notify();
        }
    }

    fn on_threads(&mut self, body: Body, cx: &mut Context<Self>) {
        match body.and_then(|b| {
            api::decode::<Vec<ThreadItem>>("/agent-requests", b).map_err(|e| e.to_string())
        }) {
            Ok(first) => {
                // Keep older pages already loaded, after the fresh first page.
                let more = first.len() == api::THREAD_PAGE;
                let ids: HashSet<String> = first.iter().map(|t| t.id.clone()).collect();
                let older: Vec<ThreadItem> = self
                    .threads
                    .iter()
                    .skip(api::THREAD_PAGE)
                    .filter(|t| !ids.contains(&t.id))
                    .cloned()
                    .collect();
                self.threads = first;
                self.threads.extend(older);
                if self.threads.len() <= api::THREAD_PAGE {
                    self.more_threads = more;
                }
                self.threads_error = None;
            }
            Err(e) => self.threads_error = Some(e),
        }
        cx.notify();
    }

    fn on_pins(&mut self, body: Body, cx: &mut Context<Self>) {
        let Ok(items) = body.and_then(|b| {
            api::decode::<Vec<ThreadItem>>("/agent-requests?for_pins", b).map_err(|e| e.to_string())
        }) else {
            return;
        };
        let mut pins = HashMap::new();
        for item in items {
            for tx in &item.transaction_ids {
                pins.entry(tx.clone()).or_insert_with(|| item.id.clone());
            }
        }
        if pins != self.pins {
            self.pins = pins;
            cx.notify();
        }
    }

    /// Load the next page of threads ("Show older threads").
    pub fn load_more_threads(&mut self, cx: &mut Context<Self>) {
        let (Some(backend), Some(last)) = (self.backend.clone(), self.threads.last().cloned())
        else {
            return;
        };
        let fut = backend.get(&routes::threads(api::THREAD_PAGE, Some(&last)));
        cx.spawn(async move |this, cx: &mut AsyncApp| {
            let r = fut.await;
            this.update(cx, |s, cx| {
                match r.and_then(|b| api::decode::<Vec<ThreadItem>>("/agent-requests", b)) {
                    Ok(page) => {
                        s.more_threads = page.len() == api::THREAD_PAGE;
                        for t in page {
                            if !s.threads.iter().any(|x| x.id == t.id) {
                                s.threads.push(t);
                            }
                        }
                    }
                    Err(e) => s.threads_error = Some(format!("{e:#}")),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    // ---- the open thread ---------------------------------------------------------------------------

    /// Show a thread in the panel (`None`: the thread list).
    pub fn open_thread(&mut self, id: Option<String>, cx: &mut Context<Self>) {
        if self.open != id {
            self.thread = None;
            self.changes = None;
            self.thread_error = None;
        }
        self.open = id.clone();
        report::event(cx, "agent_thread_opened", serde_json::json!({"id": id}));
        self.watch_open(id, cx);
        cx.notify();
    }

    fn watch_open(&mut self, id: Option<String>, cx: &mut Context<Self>) {
        self.open_watches.clear();
        let Some(id) = id else { return };
        let on_thread = {
            let id = id.clone();
            self.cb(cx, move |s, b, cx| s.on_open_thread(&id, b, cx))
        };
        let on_changes = {
            let id = id.clone();
            self.cb(cx, move |s, b, cx| {
                if s.open.as_deref() == Some(id.as_str())
                    && let Ok(c) = b.and_then(|b| {
                        api::decode::<Changes>("changes", b).map_err(|e| e.to_string())
                    })
                {
                    s.changes = Some(c);
                    cx.notify();
                }
            })
        };
        for (path, cb) in [
            (routes::thread(&id), on_thread),
            (routes::changes(&id), on_changes),
        ] {
            if let Some(w) = reads::watch(&path, cb, cx) {
                self.open_watches.push(w);
            }
        }
    }

    fn on_open_thread(&mut self, id: &str, body: Body, cx: &mut Context<Self>) {
        if self.open.as_deref() != Some(id) {
            return;
        }
        match body.and_then(|b| api::decode::<Thread>("thread", b).map_err(|e| e.to_string())) {
            Ok(t) => {
                // Opening an answer clears its "new answer" badge, for everyone.
                if let Some(answer) = t.answer_to_see()
                    && self.seen_sent.insert(answer.id.clone())
                {
                    self.mark_seen(&t.id, &answer.id, cx);
                }
                if self.thread.as_ref() != Some(&t) {
                    report::event(
                        cx,
                        "agent_thread",
                        serde_json::json!({
                            "id": t.id, "status": format!("{:?}", t.status).to_lowercase(),
                            "entries": t.entries.len(),
                            "answer": t.latest_answer().and_then(|a| a.text.clone()),
                        }),
                    );
                }
                self.thread = Some(t);
                self.thread_error = None;
            }
            Err(e) => self.thread_error = Some(e),
        }
        cx.notify();
    }

    fn mark_seen(&mut self, id: &str, answer_id: &str, cx: &mut Context<Self>) {
        let Some(backend) = self.backend.clone() else {
            return;
        };
        let body = serde_json::to_value(SeenIn {
            answer_id: answer_id.into(),
        })
        .ok();
        let fut = backend.post(&routes::seen(id), body);
        let id = id.to_string();
        cx.spawn(async move |this, cx: &mut AsyncApp| {
            let r = fut.await;
            this.update(cx, |s, cx| {
                if let Err(e) = r {
                    s.thread_error = Some(format!("{e:#}"));
                }
                s.refresh_after_write(Some(&id), cx);
            })
            .ok();
        })
        .detach();
    }

    // ---- writes -----------------------------------------------------------------------------------

    /// Refresh what a write changes: the summary, the thread list, the pins and the thread.
    fn refresh_after_write(&mut self, id: Option<&str>, cx: &mut Context<Self>) {
        reads::refresh(routes::SUMMARY, cx);
        reads::refresh(&routes::threads(api::THREAD_PAGE, None), cx);
        reads::refresh(&routes::pins(api::PIN_PAGE, None), cx);
        if let Some(id) = id {
            reads::refresh(&routes::thread(id), cx);
            reads::refresh(&routes::changes(id), cx);
        }
        cx.notify();
    }

    /// Re-read everything the store watches now.
    pub fn refresh_all(&mut self, cx: &mut Context<Self>) {
        let mut ids: Vec<String> = self.tracked.iter().map(|t| t.id.clone()).collect();
        ids.extend(self.open.clone());
        reads::refresh(routes::CONFIG, cx);
        self.refresh_after_write(None, cx);
        for id in ids {
            reads::refresh(&routes::thread(&id), cx);
            reads::refresh(&routes::changes(&id), cx);
        }
    }

    fn post(
        &self,
        path: String,
        body: Option<Value>,
        cx: &mut Context<Self>,
        done: impl FnOnce(&mut Self, anyhow::Result<Value>, &mut Context<Self>) + 'static,
    ) {
        let Some(backend) = self.backend.clone() else {
            done_later(
                cx,
                done,
                Err(anyhow::anyhow!("Sign in to your Purser server first.")),
            );
            return;
        };
        let fut = backend.post(&path, body);
        cx.spawn(async move |this, cx: &mut AsyncApp| {
            let r = fut.await;
            this.update(cx, |s, cx| done(s, r, cx)).ok();
        })
        .detach();
    }

    /// Send a new request about `anchors`. `done` hears the new thread or the server's refusal.
    pub fn send(
        &mut self,
        mode: Mode,
        text: String,
        anchors: Vec<ApiAnchor>,
        view: Option<View>,
        cx: &mut Context<Self>,
        done: impl FnOnce(Result<Thread, String>, &mut App) + 'static,
    ) {
        let body = CreateIn {
            mode,
            text,
            anchors,
            view,
        };
        let body = serde_json::to_value(body).ok();
        self.post(routes::CREATE.into(), body, cx, move |s, r, cx| {
            let r = r.and_then(|b| api::decode::<Thread>("/agent-requests", b));
            match r {
                Ok(t) => {
                    report::event(
                        cx,
                        "agent_request_sent",
                        serde_json::json!({"id": t.id, "mode": format!("{:?}", t.mode).to_lowercase(),
                                           "anchors": t.anchors.len(), "status": format!("{:?}", t.status).to_lowercase()}),
                    );
                    if t.mode == Mode::Change {
                        s.track(&t.id, 0, cx);
                    }
                    s.open_thread(Some(t.id.clone()), cx);
                    s.refresh_after_write(Some(&t.id), cx);
                    s.play_agent(cx);
                    cx.emit(StoreEvent::ShowPanel);
                    done(Ok(t), cx);
                }
                Err(e) => {
                    report::event(cx, "agent_request_failed", serde_json::json!({"error": format!("{e:#}")}));
                    done(Err(format!("{e:#}")), cx);
                }
            }
        });
    }

    /// A follow-up in the open thread.
    pub fn reply(
        &mut self,
        id: &str,
        text: String,
        mode: Mode,
        cx: &mut Context<Self>,
        done: impl FnOnce(Result<(), String>, &mut App) + 'static,
    ) {
        let body = serde_json::to_value(ReplyIn {
            text,
            mode: Some(mode),
        })
        .ok();
        let id = id.to_string();
        self.post(routes::reply(&id), body, cx, move |s, r, cx| {
            match r.and_then(|b| api::decode::<Thread>("reply", b)) {
                Ok(t) => {
                    report::event(
                        cx,
                        "agent_reply_sent",
                        serde_json::json!({"id": t.id, "mode": format!("{mode:?}").to_lowercase()}),
                    );
                    if mode == Mode::Change {
                        let after = t.entries.last().map_or(0, |e| e.seq);
                        s.track(&t.id, after, cx);
                    }
                    s.refresh_after_write(Some(&id), cx);
                    s.play_agent(cx);
                    done(Ok(()), cx);
                }
                Err(e) => done(Err(format!("{e:#}")), cx),
            }
        });
    }

    /// Resend an expired or cleared request as a new one.
    pub fn resend(
        &mut self,
        id: &str,
        cx: &mut Context<Self>,
        done: impl FnOnce(Result<(), String>, &mut App) + 'static,
    ) {
        self.post(routes::resend(id), None, cx, move |s, r, cx| {
            match r.and_then(|b| api::decode::<Thread>("resend", b)) {
                Ok(t) => {
                    report::event(cx, "agent_resent", serde_json::json!({"id": t.id}));
                    if t.mode == Mode::Change {
                        s.track(&t.id, 0, cx);
                    }
                    s.open_thread(Some(t.id.clone()), cx);
                    s.refresh_after_write(Some(&t.id), cx);
                    s.play_agent(cx);
                    done(Ok(()), cx);
                }
                Err(e) => done(Err(format!("{e:#}")), cx),
            }
        });
    }

    /// Clear the queue (anyone signed in may).
    pub fn clear_queue(
        &mut self,
        cx: &mut Context<Self>,
        done: impl FnOnce(Result<u32, String>, &mut App) + 'static,
    ) {
        self.post(routes::CLEAR.into(), None, cx, move |s, r, cx| {
            match r.and_then(|b| api::decode::<api::ClearOut>("clear", b)) {
                Ok(c) => {
                    report::event(
                        cx,
                        "agent_queue_cleared",
                        serde_json::json!({"cleared": c.cleared}),
                    );
                    s.refresh_after_write(None, cx);
                    let open = s.open.clone();
                    if let Some(id) = open {
                        reads::refresh(&routes::thread(&id), cx);
                    }
                    done(Ok(c.cleared), cx);
                }
                Err(e) => done(Err(format!("{e:#}")), cx),
            }
        });
    }

    /// The synthetic demo answers by itself, a moment later (`PURSER_SYNTHETIC_AGENT=1`).
    fn play_agent(&mut self, cx: &mut Context<Self>) {
        let (true, Some(fake)) = (self.scripted, self.fake.clone()) else {
            return;
        };
        cx.spawn(async move |this, cx: &mut AsyncApp| {
            cx.background_executor()
                .timer(Duration::from_millis(1500))
                .await;
            fake.run_scripted_agent();
            this.update(cx, |s, cx| s.refresh_all(cx)).ok();
        })
        .detach();
    }

    // ---- change requests --------------------------------------------------------------------------

    fn tracked_watches(&mut self, id: &str, cx: &mut Context<Self>) -> Vec<Watch> {
        let on_thread = {
            let id = id.to_string();
            self.cb(cx, move |s, b, cx| {
                if let Ok(t) =
                    b.and_then(|b| api::decode::<Thread>("thread", b).map_err(|e| e.to_string()))
                {
                    s.on_tracked(&id, Some(t), None, cx);
                }
            })
        };
        let on_changes = {
            let id = id.to_string();
            self.cb(cx, move |s, b, cx| {
                if let Ok(c) =
                    b.and_then(|b| api::decode::<Changes>("changes", b).map_err(|e| e.to_string()))
                {
                    s.on_tracked(&id, None, Some(c), cx);
                }
            })
        };
        [
            (routes::thread(id), on_thread),
            (routes::changes(id), on_changes),
        ]
        .into_iter()
        .filter_map(|(p, cb)| reads::watch(&p, cb, cx))
        .collect()
    }

    fn track(&mut self, id: &str, after_seq: i64, cx: &mut Context<Self>) {
        if let Some(t) = self.tracked.iter_mut().find(|t| t.id == id) {
            t.after_seq = after_seq;
            return;
        }
        let watches = self.tracked_watches(id, cx);
        self.tracked.push(Tracked {
            id: id.into(),
            after_seq,
            thread: None,
            changes: None,
            glowed: HashSet::new(),
            known: HashSet::new(),
            announced: HashSet::new(),
            dismissed: HashSet::new(),
            completions: Vec::new(),
            _watches: watches,
        });
    }

    fn on_tracked(
        &mut self,
        id: &str,
        thread: Option<Thread>,
        changes: Option<Changes>,
        cx: &mut Context<Self>,
    ) {
        let name = self.agent_name();
        let Some(t) = self.tracked.iter_mut().find(|t| t.id == id) else {
            return;
        };
        if let Some(th) = thread {
            t.thread = Some(th);
        }
        if let Some(c) = changes {
            t.changes = Some(c);
        }
        // New entities the agent changed: rows showing them glow, with the agent's name.
        let mut fresh = Vec::new();
        if let Some(c) = &t.changes {
            for e in c.entities() {
                if t.glowed.insert(e.clone()) {
                    fresh.push(e);
                }
            }
        }
        // New answers to a change request after the tracked message: Request done cards.
        let mut answered = false;
        if let (Some(th), Some(c)) = (&t.thread, &t.changes) {
            for e in &th.entries {
                if e.kind == EntryKind::Answer
                    && e.mode == Some(Mode::Change)
                    && e.seq > t.after_seq
                    && !t.known.contains(&e.id)
                    && !t.dismissed.contains(&e.id)
                {
                    t.known.insert(e.id.clone());
                    t.completions.push(Completion {
                        request_id: th.id.clone(),
                        answer: e.clone(),
                        count: c.count_for_answer(&e.id),
                    });
                    answered = true;
                }
            }
        }
        if answered {
            reads::refresh(routes::SUMMARY, cx);
            reads::refresh(&routes::pins(api::PIN_PAGE, None), cx);
            // The changes read may predate the answer: read it again for the answer's count.
            reads::refresh(&routes::changes(&t.id), cx);
        }
        // Announce each Request done once the changes read knows its answer (the two reads
        // arrive separately, in either order).
        if let Some(c) = &t.changes {
            for done in &t.completions {
                let id = &done.answer.id;
                let known = c.answer_record_counts.contains_key(id)
                    || c.reported.iter().any(|r| &r.answer_id == id);
                if known && t.announced.insert(id.clone()) {
                    report::event(
                        cx,
                        "agent_request_done",
                        serde_json::json!({"id": done.request_id, "changed": c.count_for_answer(id),
                                           "text": done.answer.text}),
                    );
                }
            }
        }
        if !fresh.is_empty() {
            report::event(
                cx,
                "agent_changed_entities",
                serde_json::json!({"entities": fresh.iter().map(|(k, i)| format!("{k}/{i}")).collect::<Vec<_>>()}),
            );
            cx.emit(StoreEvent::Changed {
                entities: fresh,
                agent: Some(name),
            });
        }
        cx.notify();
    }

    /// The Request done cards to show, oldest first.
    pub fn completions(&self) -> Vec<Completion> {
        // The count comes from the newest changes read: the thread's read and the changes
        // read arrive separately, in either order.
        self.tracked
            .iter()
            .flat_map(|t| {
                t.completions.iter().map(move |c| Completion {
                    count: t
                        .changes
                        .as_ref()
                        .map_or(c.count, |ch| ch.count_for_answer(&c.answer.id)),
                    ..c.clone()
                })
            })
            .collect()
    }

    /// Dismiss a Request done card; a finished request is no longer followed.
    pub fn dismiss(&mut self, answer_id: &str, cx: &mut Context<Self>) {
        for t in &mut self.tracked {
            t.completions.retain(|c| c.answer.id != answer_id);
            t.dismissed.insert(answer_id.into());
        }
        self.tracked.retain(|t| {
            !(t.completions.is_empty()
                && t.thread
                    .as_ref()
                    .is_some_and(|th| th.status == Status::Answered))
        });
        report::event(
            cx,
            "agent_done_dismissed",
            serde_json::json!({"answer": answer_id}),
        );
        cx.notify();
    }

    /// The working strips: claimed change requests the person is waiting on.
    pub fn working(&self) -> Vec<Working> {
        self.tracked
            .iter()
            .filter_map(|t| {
                let th = t.thread.as_ref()?;
                if th.status != Status::Claimed || th.follow_up_mode() != Mode::Change {
                    return None;
                }
                let person = th.latest_person()?;
                if person.seq < t.after_seq {
                    return None;
                }
                Some(Working {
                    request_id: th.id.clone(),
                    first_line: super::words::first_line(person.text.as_deref().unwrap_or(""))
                        .to_string(),
                    changed: t.changes.as_ref().and_then(|c| c.active_record_count),
                })
            })
            .collect()
    }

    /// A transaction's account, for a reference chip that points outside the current page.
    pub fn transaction_account(
        &self,
        tx_id: &str,
        cx: &mut Context<Self>,
        done: impl FnOnce(Result<Option<String>, String>, &mut App) + 'static,
    ) {
        let Some(backend) = self.backend.clone() else {
            return;
        };
        let fut = backend.get(&routes::transaction(tx_id));
        cx.spawn(async move |_, cx: &mut AsyncApp| {
            let r = fut
                .await
                .map_err(|e| format!("{e:#}"))
                .map(|v| account_of(&v));
            cx.update(|cx| done(r, cx));
        })
        .detach();
    }
}

/// The account a `TransactionOut` belongs to: `account_id`, else the posting on its own account.
pub fn account_of(v: &Value) -> Option<String> {
    if let Some(a) = v.get("account_id").and_then(Value::as_str) {
        return Some(a.into());
    }
    let path = v.get("account_path").and_then(Value::as_str);
    v.get("postings")?.as_array()?.iter().find_map(|p| {
        let id = p.get("account_id")?.as_str()?;
        match (path, p.get("account_path").and_then(Value::as_str)) {
            (Some(a), Some(b)) if a != b => None,
            _ => Some(id.to_string()),
        }
    })
}

fn done_later<S: 'static>(
    cx: &mut Context<S>,
    done: impl FnOnce(&mut S, anyhow::Result<Value>, &mut Context<S>) + 'static,
    r: anyhow::Result<Value>,
) {
    cx.spawn(async move |this, cx: &mut AsyncApp| {
        this.update(cx, |s, cx| done(s, r, cx)).ok();
    })
    .detach();
}

/// The app's one store, for views that are not handed it (pages, the shell's helpers).
pub struct StoreGlobal(pub gpui::WeakEntity<AgentStore>);

impl gpui::Global for StoreGlobal {}

pub fn global(cx: &App) -> Option<Entity<AgentStore>> {
    cx.try_global::<StoreGlobal>().and_then(|g| g.0.upgrade())
}

impl AgentStore {
    /// The server the store reads from (pages re-read changed rows through it).
    pub fn backend(&self) -> Option<SharedBackend> {
        self.backend.clone()
    }
}

impl AgentStore {
    /// An entity's values before a followed change request changed it, from Purser's record
    /// (the earliest audit row for it): what a row shows struck through when the new values
    /// reached the page before the agent's answer did.
    pub fn recorded_before(
        &self,
        kind: &str,
        id: &str,
    ) -> Option<serde_json::Map<String, serde_json::Value>> {
        self.tracked
            .iter()
            .filter_map(|t| t.changes.as_ref())
            .flat_map(|c| c.record.iter())
            .filter(|r| r.entity_type == kind && r.entity_id.as_deref() == Some(id))
            .min_by(|a, b| a.at.cmp(&b.at))
            .and_then(|r| r.before.clone())
    }
}
