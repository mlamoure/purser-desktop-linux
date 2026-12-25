//! An in-memory stand-in for the server's agent-request routes, with a scripted agent.
//!
//! It answers the same paths with the same JSON as the server (`/agent-requests…`,
//! `/config/agent-ui`, `/transactions/{id}` for synthetic rows), keeps the request lifecycle
//! (queued → claimed → answered, follow-ups back to queued, expiry and clearing), and lets a test
//! or the synthetic demo play the person's agent: connect, claim, post activity, change a
//! transaction, answer. The app cannot tell it from a server, which is the point: the in-process
//! walkthroughs drive the real store and views through it. Synthetic data only.

use super::api::{
    AgentInfo, AgentState, AgentUiConfig, ApiAnchor, Changes, CreateIn, Entry, EntryKind, Mode,
    Outcome, Record, ReplyIn, ReportedChange, ResolvedRef, SeenIn, Status, Summary, Thread,
    ThreadItem, Undo,
};
use super::backend::{Backend, Fut};
use super::time;
use crate::data::{self, Row};
use anyhow::{Result, anyhow, bail};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};

struct Req {
    thread: Thread,
    /// The claim window's start (entries after it are replies made during the claim).
    claim_seq: Option<i64>,
    reported: Vec<ReportedChange>,
    record: Vec<Record>,
    answer_counts: BTreeMap<String, u32>,
    active: u32,
}

struct State {
    agent: AgentInfo,
    config: AgentUiConfig,
    requests: Vec<Req>,
    ledger: HashMap<String, Row>,
    next: u64,
    seq: i64,
    calls: Vec<String>,
    /// Refuse every call (a server that went away).
    offline: bool,
}

/// The fake server. Cheap to clone; clones share one state.
#[derive(Clone)]
pub struct FakeServer(Arc<Mutex<State>>);

pub const PERSON: &str = "Synthetic Person";

impl Default for FakeServer {
    fn default() -> Self {
        Self::new()
    }
}

impl FakeServer {
    /// A server whose agent has never been heard from.
    pub fn new() -> Self {
        FakeServer(Arc::new(Mutex::new(State {
            agent: AgentInfo {
                state: AgentState::Never,
                name: "Agent".into(),
                icon_url: None,
                last_heard_at: None,
                token_name: None,
            },
            config: AgentUiConfig {
                agent_ui_enabled: true,
                agent_ui_name: String::new(),
                agent_ui_icon: None,
                agent_ui_expire_days: 7,
                public_url: "https://purser.example.com:8443".into(),
            },
            requests: Vec::new(),
            ledger: HashMap::new(),
            next: 0,
            seq: 0,
            calls: Vec::new(),
            offline: false,
        })))
    }

    fn with<T>(&self, f: impl FnOnce(&mut State) -> T) -> T {
        f(&mut self.0.lock().expect("fake server state"))
    }

    // ---- the person's agent (what a test or the demo plays) -----------------------------------

    /// Name the agent (Settings → Custom name).
    pub fn set_name(&self, name: &str) {
        self.with(|s| {
            s.config.agent_ui_name = name.into();
            s.agent.name = super::words::agent_name(name);
        });
    }

    /// The agent calls in (a socket or a request call): connected.
    pub fn connect(&self) {
        self.with(|s| {
            s.agent.state = AgentState::Connected;
            s.agent.last_heard_at = Some(time::format(time::now()));
            s.agent.token_name = Some("Synthetic agent".into());
        });
    }

    /// Five quiet minutes later: heard from before, not now.
    pub fn disconnect(&self) {
        self.with(|s| {
            s.agent.state = AgentState::Disconnected;
            s.agent.last_heard_at = Some(time::format(time::now() - 600));
        });
    }

    pub fn set_offline(&self, offline: bool) {
        self.with(|s| s.offline = offline);
    }

    /// The paths the app called, in order (`GET /agent-requests/summary`).
    pub fn calls(&self) -> Vec<String> {
        self.with(|s| s.calls.clone())
    }

    pub fn status(&self, id: &str) -> Option<Status> {
        self.with(|s| s.find(id).map(|r| r.thread.status))
    }

    /// Claim the oldest queued request.
    pub fn claim_next(&self) -> Option<String> {
        self.with(|s| {
            s.hear();
            let ix = s
                .requests
                .iter()
                .enumerate()
                .filter(|(_, r)| r.thread.status == Status::Queued)
                .min_by(|a, b| a.1.thread.queued_at.cmp(&b.1.thread.queued_at))
                .map(|(i, _)| i)?;
            let seq = s.seq;
            let now = time::format(time::now());
            let r = &mut s.requests[ix];
            r.thread.status = Status::Claimed;
            r.thread.claimed_at = Some(now);
            r.claim_seq = Some(seq);
            r.active = 0;
            Some(r.thread.id.clone())
        })
    }

    pub fn activity(&self, id: &str, text: &str) {
        self.with(|s| {
            s.hear();
            let e = s.entry(EntryKind::Activity, Some(text.into()), None);
            if let Some(r) = s.find_mut(id) {
                r.thread.entries.push(e);
            }
        });
    }

    /// Change a transaction's payee as the agent's token would, inside every open claim
    /// (Purser's record is the audit rows written inside the claim windows).
    pub fn change_payee(&self, tx_id: &str, payee: &str) -> Result<()> {
        self.with(|s| {
            let before = s
                .transaction(tx_id)
                .ok_or_else(|| anyhow!("no such transaction"))?;
            let mut after = before.clone();
            after.payee = payee.into();
            s.ledger.insert(tx_id.into(), after);
            let n = s.next_id();
            let at = time::format(time::now());
            for r in s
                .requests
                .iter_mut()
                .filter(|r| r.thread.status == Status::Claimed)
            {
                r.active += 1;
                r.record.push(Record {
                    audit_id: n.clone(),
                    seq: None,
                    at: at.clone(),
                    entity_type: "transaction".into(),
                    entity_id: Some(tx_id.into()),
                    action: "transaction.update_transaction".into(),
                    before: Some(
                        json!({"payee": before.payee})
                            .as_object()
                            .cloned()
                            .unwrap_or_default(),
                    ),
                    after: Some(
                        json!({"payee": payee})
                            .as_object()
                            .cloned()
                            .unwrap_or_default(),
                    ),
                    undo: Some(Undo {
                        tool: "update_transaction".into(),
                        arguments: Default::default(),
                    }),
                });
            }
            Ok(())
        })
    }

    /// Answer a claimed request. `changes` is what the agent reports it changed.
    pub fn answer(
        &self,
        id: &str,
        text: &str,
        refs: Vec<(String, String)>,
        changes: Vec<(String, String, String)>,
        suggested_change: Option<String>,
        outcome: Outcome,
    ) -> Result<()> {
        self.with(|s| {
            s.hear();
            let labels: Vec<ResolvedRef> = refs
                .iter()
                .map(|(kind, rid)| ResolvedRef {
                    kind: kind.clone(),
                    id: rid.clone(),
                    label: s.label(kind, rid),
                })
                .collect();
            let change_labels: Vec<Option<String>> = changes
                .iter()
                .map(|(k, i, _)| Some(s.label(k, i)))
                .collect();
            let mut e = s.entry(EntryKind::Answer, Some(text.into()), None);
            e.refs = labels;
            e.suggested_change = suggested_change;
            e.outcome = Some(outcome);
            let now = time::format(time::now());
            let r = s.find_mut(id).ok_or_else(|| anyhow!("no such request"))?;
            if r.thread.status != Status::Claimed {
                bail!("the request is not claimed");
            }
            e.mode = Some(r.thread.follow_up_mode());
            let answer_id = e.id.clone();
            let claim_seq = r.claim_seq.unwrap_or(0);
            // A reply made during the claim sends the request back to the queue after this answer.
            let replied = r
                .thread
                .entries
                .iter()
                .any(|x| x.kind == EntryKind::Reply && x.seq > claim_seq);
            r.thread.entries.push(e);
            for ((kind, cid, note), label) in changes.into_iter().zip(change_labels) {
                r.reported.push(ReportedChange {
                    answer_id: answer_id.clone(),
                    kind,
                    id: cid,
                    label,
                    not_found: false,
                    note,
                });
            }
            r.answer_counts.insert(answer_id, r.active);
            r.active = 0;
            r.thread.answered_at = Some(now.clone());
            r.thread.outcome = Some(outcome);
            r.claim_seq = None;
            if replied {
                r.thread.status = Status::Queued;
                r.thread.queued_at = now;
                r.thread.follow_up = true;
            } else {
                r.thread.status = Status::Answered;
                r.thread.seen_at = None;
            }
            Ok(())
        })
    }

    /// Expire every queued request (their `agent_ui_expire_days` passed).
    pub fn expire_queued(&self) {
        self.with(|s| {
            for r in &mut s.requests {
                if r.thread.status == Status::Queued {
                    r.thread.status = Status::Expired;
                }
            }
        });
    }

    /// The scripted agent: claim each queued request and answer it. A question gets an answer
    /// about its first anchor, with a reference chip to it; a change request on a transaction
    /// renames its payee and reports that. Returns how many it answered.
    pub fn run_scripted_agent(&self) -> usize {
        let mut n = 0;
        while let Some(id) = self.claim_next() {
            let thread = self.with(|s| s.find(&id).map(|r| r.thread.clone()));
            let Some(thread) = thread else { break };
            self.activity(&id, "Reading the register");
            let mode = thread.follow_up_mode();
            let tx = thread
                .anchors
                .iter()
                .find_map(|a| a.transaction_id().map(String::from));
            let label = thread
                .anchors
                .first()
                .map(ApiAnchor::display)
                .unwrap_or_default();
            let result = match (mode, tx) {
                (Mode::Change, Some(tx)) => {
                    let old = self.with(|s| s.transaction(&tx).map(|r| r.payee));
                    let new = format!("{} (reviewed)", old.unwrap_or_default());
                    self.change_payee(&tx, &new).and_then(|_| {
                        self.answer(
                            &id,
                            &format!("Renamed the payee to **{new}**."),
                            vec![("transaction".into(), tx.clone())],
                            vec![("transaction".into(), tx, "Renamed the payee".into())],
                            None,
                            Outcome::Answered,
                        )
                    })
                }
                (Mode::Change, None) => self.answer(
                    &id,
                    "There was nothing here I could change.",
                    vec![],
                    vec![],
                    None,
                    Outcome::CouldNot,
                ),
                (Mode::Question, tx) => self.answer(
                    &id,
                    &format!(
                        "About **{label}**:\n\n- It matches the usual amount.\n- Nothing looks unusual."
                    ),
                    tx.iter().map(|t| ("transaction".into(), t.clone())).collect(),
                    vec![],
                    Some("mark it reviewed".into()),
                    Outcome::Answered,
                ),
            };
            if result.is_ok() {
                n += 1;
            }
        }
        n
    }

    // ---- the routes -----------------------------------------------------------------------------

    fn route(&self, method: &str, path: &str, body: Option<Value>) -> Result<Value> {
        self.with(|s| {
            s.calls.push(format!("{method} {path}"));
            if s.offline {
                bail!("reaching your Purser server: connection refused");
            }
            let (p, q) = path.split_once('?').unwrap_or((path, ""));
            let query: HashMap<String, String> = url::form_urlencoded::parse(q.as_bytes())
                .into_owned()
                .collect();
            let segs: Vec<&str> = p.trim_start_matches('/').split('/').collect();
            match (method, segs.as_slice()) {
                ("GET", ["agent-requests", "questions"]) => Ok(serde_json::json!({
                    "transaction": {"question": ["Is this usual?"], "change": ["Update the category."]},
                    "chart": {"question": ["What stands out here?"]},
                    "many": {"question": ["Compare these."]}
                })),
                ("GET", ["agent-requests", "summary"]) => Ok(serde_json::to_value(s.summary())?),
                ("GET", ["config", "agent-ui"]) => Ok(serde_json::to_value(&s.config)?),
                ("PUT", ["config"]) => {
                    if let Some(on) = body
                        .as_ref()
                        .and_then(|b| b.get("agent_ui_enabled"))
                        .and_then(Value::as_bool)
                    {
                        s.config.agent_ui_enabled = on;
                    }
                    Ok(serde_json::json!({}))
                }
                ("GET", ["agent-requests"]) => Ok(Value::Array(s.list(&query))),
                ("POST", ["agent-requests"]) => {
                    let body: CreateIn = serde_json::from_value(body.unwrap_or(Value::Null))?;
                    s.create(body)
                }
                ("POST", ["agent-requests", "clear"]) => {
                    let mut n = 0;
                    for r in &mut s.requests {
                        if r.thread.status == Status::Queued {
                            r.thread.status = Status::Cleared;
                            n += 1;
                        }
                    }
                    Ok(json!({"cleared": n}))
                }
                ("GET", ["agent-requests", id]) => s.thread_json(id),
                ("GET", ["agent-requests", id, "changes"]) => {
                    let r = s.find(id).ok_or_else(|| anyhow!("Request not found"))?;
                    let reported_keys: Vec<(String, String)> = r
                        .reported
                        .iter()
                        .map(|c| (c.kind.clone(), c.id.clone()))
                        .collect();
                    let mut unreported = Vec::new();
                    for rec in &r.record {
                        if let Some(eid) = &rec.entity_id {
                            let k = (rec.entity_type.clone(), eid.clone());
                            if !reported_keys.contains(&k) {
                                unreported.push(json!({"kind": k.0, "id": k.1}));
                            }
                        }
                    }
                    let c = Changes {
                        reported: r.reported.clone(),
                        record: r.record.clone(),
                        unreported: serde_json::from_value(Value::Array(unreported))?,
                        overlap: false,
                        answer_record_counts: r.answer_counts.clone(),
                        active_record_count: Some(r.active),
                    };
                    Ok(serde_json::to_value(c)?)
                }
                ("POST", ["agent-requests", id, "reply"]) => {
                    let body: ReplyIn = serde_json::from_value(body.unwrap_or(Value::Null))?;
                    check_text(&body.text)?;
                    let id = id.to_string();
                    let mut e = s.entry(EntryKind::Reply, Some(body.text.clone()), Some(PERSON));
                    let now = time::format(time::now());
                    let r = s
                        .find_mut(&id)
                        .ok_or_else(|| anyhow!("Request not found"))?;
                    if r.thread.closed() {
                        bail!("This request is closed; resend it instead.");
                    }
                    e.mode = Some(body.mode.unwrap_or(r.thread.follow_up_mode()));
                    r.thread.entries.push(e);
                    r.thread.text_preview = Some(preview(&body.text));
                    if r.thread.status == Status::Answered {
                        r.thread.status = Status::Queued;
                        r.thread.queued_at = now;
                        r.thread.follow_up = true;
                    }
                    s.thread_json(&id)
                }
                ("POST", ["agent-requests", id, "seen"]) => {
                    let body: SeenIn = serde_json::from_value(body.unwrap_or(Value::Null))?;
                    let id = id.to_string();
                    let now = time::format(time::now());
                    let r = s
                        .find_mut(&id)
                        .ok_or_else(|| anyhow!("Request not found"))?;
                    if r.thread.latest_answer().map(|a| a.id.as_str())
                        == Some(body.answer_id.as_str())
                    {
                        r.thread.seen_at = Some(now);
                    }
                    s.thread_json(&id)
                }
                ("POST", ["agent-requests", id, "resend"]) => {
                    let r = s.find(id).ok_or_else(|| anyhow!("Request not found"))?;
                    let last = r
                        .thread
                        .latest_person()
                        .ok_or_else(|| anyhow!("Nothing to resend"))?;
                    let body = CreateIn {
                        mode: last.mode.unwrap_or(r.thread.mode),
                        text: last.text.clone().unwrap_or_default(),
                        anchors: r.thread.anchors.clone(),
                        view: r.thread.view.clone(),
                    };
                    s.create(body)
                }
                // The synthetic person is an administrator (the connect steps' token link).
                ("GET", ["auth", "me"]) => Ok(serde_json::json!({
                    "user": {"email": "admin@example.com", "role": "admin"}
                })),
                ("GET", ["transactions", id]) => s
                    .transaction(id)
                    .map(|r| data::row_json(&r))
                    .ok_or_else(|| anyhow!("Transaction not found")),
                _ => bail!("Not Found"),
            }
        })
    }
}

fn check_text(t: &str) -> Result<()> {
    if t.trim().is_empty() || t.chars().count() > super::api::MAX_TEXT {
        bail!("text: between 1 and {} characters", super::api::MAX_TEXT);
    }
    Ok(())
}

fn preview(t: &str) -> String {
    t.chars().take(120).collect()
}

impl State {
    fn next_id(&mut self) -> String {
        self.next += 1;
        format!("{:08x}-fa4e-4000-8000-{:012x}", self.next, self.next)
    }

    fn hear(&mut self) {
        self.agent.state = AgentState::Connected;
        self.agent.last_heard_at = Some(time::format(time::now()));
        if self.agent.token_name.is_none() {
            self.agent.token_name = Some("Synthetic agent".into());
        }
    }

    fn entry(&mut self, kind: EntryKind, text: Option<String>, author: Option<&str>) -> Entry {
        self.seq += 1;
        Entry {
            id: self.next_id(),
            seq: self.seq,
            at: time::format(time::now()),
            kind,
            author_name: author.map(String::from),
            text,
            refs: vec![],
            suggested_change: None,
            mode: None,
            outcome: None,
        }
    }

    fn find(&self, id: &str) -> Option<&Req> {
        self.requests.iter().find(|r| r.thread.id == id)
    }

    fn find_mut(&mut self, id: &str) -> Option<&mut Req> {
        self.requests.iter_mut().find(|r| r.thread.id == id)
    }

    fn transaction(&self, id: &str) -> Option<Row> {
        self.ledger
            .get(id)
            .cloned()
            .or_else(|| data::synthetic_by_id(id))
    }

    fn label(&self, kind: &str, id: &str) -> String {
        match kind {
            "transaction" => self
                .transaction(id)
                .map(|r| r.anchor_label())
                .unwrap_or_else(|| "Transaction".into()),
            k => super::words::field_name(k),
        }
    }

    fn summary(&self) -> Summary {
        let count = |st: Status| {
            self.requests
                .iter()
                .filter(|r| r.thread.status == st)
                .count() as u32
        };
        Summary {
            queued: count(Status::Queued),
            claimed: count(Status::Claimed),
            answered_unseen: self
                .requests
                .iter()
                .filter(|r| r.thread.status == Status::Answered && r.thread.seen_at.is_none())
                .count() as u32,
            agent: self.agent.clone(),
        }
    }

    fn item(r: &Req) -> ThreadItem {
        let t = &r.thread;
        ThreadItem {
            id: t.id.clone(),
            mode: t.mode,
            status: t.status,
            kinds: t.kinds.clone(),
            created_at: t.created_at.clone(),
            queued_at: t.queued_at.clone(),
            text_preview: t.text_preview.clone(),
            follow_up: t.follow_up,
            transaction_ids: t
                .anchors
                .iter()
                .filter_map(|a| a.transaction_id().map(String::from))
                .collect(),
            holdings: t.anchors.iter().filter_map(|a| a.holding()).collect(),
            answered_at: t.answered_at.clone(),
            seen_at: t.seen_at.clone(),
        }
    }

    fn list(&self, q: &HashMap<String, String>) -> Vec<Value> {
        let limit: usize = q.get("limit").and_then(|l| l.parse().ok()).unwrap_or(30);
        let pins = q.get("for_pins").map(String::as_str) == Some("true");
        let now = time::now();
        let mut items: Vec<&Req> = self
            .requests
            .iter()
            .filter(|r| {
                !pins
                    || r.thread.status.open()
                    || (r.thread.status == Status::Answered
                        && r.thread
                            .answered_at
                            .as_deref()
                            .and_then(time::parse)
                            .is_some_and(|a| now - a < 7 * 86_400))
            })
            .filter(|r| {
                !pins
                    || r.thread
                        .anchors
                        .iter()
                        .any(|a| a.transaction_id().is_some())
            })
            .collect();
        // Open threads first (not for pins), then newest first; ids break ties.
        items.sort_by(|a, b| {
            let open = |r: &Req| !pins && r.thread.status.open();
            open(b)
                .cmp(&open(a))
                .then(b.thread.created_at.cmp(&a.thread.created_at))
                .then(b.thread.id.cmp(&a.thread.id))
        });
        if let Some(before) = q.get("before_id")
            && let Some(pos) = items.iter().position(|r| &r.thread.id == before)
        {
            items.drain(..=pos);
        }
        items
            .into_iter()
            .take(limit)
            .map(|r| serde_json::to_value(Self::item(r)).unwrap_or(Value::Null))
            .collect()
    }

    fn thread_json(&self, id: &str) -> Result<Value> {
        let r = self.find(id).ok_or_else(|| anyhow!("Request not found"))?;
        Ok(serde_json::to_value(&r.thread)?)
    }

    fn create(&mut self, body: CreateIn) -> Result<Value> {
        check_text(&body.text)?;
        if body.anchors.is_empty() || body.anchors.len() > super::api::MAX_ANCHORS {
            bail!("anchors: between 1 and {}", super::api::MAX_ANCHORS);
        }
        let now = time::format(time::now());
        let id = self.next_id();
        let mut q = self.entry(EntryKind::Question, Some(body.text.clone()), Some(PERSON));
        q.mode = Some(body.mode);
        let mut kinds: Vec<String> = body.anchors.iter().map(|a| a.kind().to_string()).collect();
        kinds.dedup();
        let thread = Thread {
            id: id.clone(),
            mode: body.mode,
            status: Status::Queued,
            kinds,
            created_at: now.clone(),
            queued_at: now,
            text_preview: Some(preview(&body.text)),
            follow_up: false,
            anchors: body.anchors,
            view: body.view,
            asker_name: Some(PERSON.into()),
            claimed_at: None,
            answered_at: None,
            outcome: None,
            seen_at: None,
            entries: vec![q],
        };
        self.requests.push(Req {
            thread,
            claim_seq: None,
            reported: vec![],
            record: vec![],
            answer_counts: BTreeMap::new(),
            active: 0,
        });
        self.thread_json(&id)
    }
}

impl Backend for FakeServer {
    fn get(&self, path: &str) -> Fut<Value> {
        let r = self.route("GET", path, None);
        Box::pin(async move { r })
    }

    fn post(&self, path: &str, body: Option<Value>) -> Fut<Value> {
        let r = self.route("POST", path, body);
        Box::pin(async move { r })
    }

    fn put(&self, path: &str, body: Option<Value>) -> Fut<Value> {
        let r = self.route("PUT", path, body);
        Box::pin(async move { r })
    }
}
