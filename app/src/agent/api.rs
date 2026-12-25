//! The server's agent-request shapes (`openapi.json`: `/agent-requests…`, `/config/agent-ui`),
//! as the app reads and sends them. Field names are the server's; nothing here is renamed, so a
//! body decodes exactly as the REST read or the `/live` snapshot carries it.
//!
//! Until the API client is generated from `openapi.json` (DESIGN.md §2), these hand-written types
//! are the contract; `app/tests/agent.rs` decodes the server's own example bodies.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeMap;

/// The most items one request may be about (`CreateIn.anchors.maxItems`).
pub const MAX_ANCHORS: usize = 20;
/// The longest message a person may send (`PersonText.maxLength`).
pub const MAX_TEXT: usize = 4000;
/// Threads per page of the panel's list (the web app's `THREAD_PAGE_SIZE`).
pub const THREAD_PAGE: usize = 30;
/// Items per page of the pin projection.
pub const PIN_PAGE: usize = 100;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    Question,
    Change,
}

impl Mode {
    /// The switch's words (Ask / Have it change something), the same in every Purser app.
    pub fn switch_label(self) -> &'static str {
        match self {
            Mode::Question => "Ask",
            Mode::Change => "Have it change something",
        }
    }

    /// How a thread names its mode.
    pub fn thread_label(self) -> &'static str {
        match self {
            Mode::Question => "Ask",
            Mode::Change => "Change request",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Queued,
    Claimed,
    Answered,
    Expired,
    Cleared,
}

impl Status {
    pub fn words(self) -> &'static str {
        match self {
            Status::Queued => "Queued",
            Status::Claimed => "Working",
            Status::Answered => "Answered",
            Status::Expired => "Expired",
            Status::Cleared => "Cleared",
        }
    }

    pub fn open(self) -> bool {
        matches!(self, Status::Queued | Status::Claimed)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EntryKind {
    Question,
    Reply,
    Activity,
    Answer,
    System,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Answered,
    CouldNot,
}

/// What a request is about (`Anchor`, discriminated by `kind`). The person never types one: the
/// focused item, the picked item or the page produces it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ApiAnchor {
    Transaction {
        transaction_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        account_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        filters: Option<Map<String, Value>>,
    },
    Account {
        account_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        field: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<String>,
    },
    BudgetLine {
        budget_id: String,
        category: String,
        period: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<String>,
    },
    ScheduleItem {
        schedule_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        occurrence_date: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<String>,
    },
    Chart {
        #[serde(flatten)]
        fields: Map<String, Value>,
        chart: String,
        range: Value,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        account_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        budget_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        category: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        series: Option<Vec<String>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<String>,
    },
    // Keep all investment dimensions (scope, period, benchmark, etc.) when reading
    // a thread and using its anchors again in a suggested request.
    Figure {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<String>,
        #[serde(flatten)]
        fields: Map<String, Value>,
    },
    PerformanceBreakdown {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<String>,
        #[serde(flatten)]
        fields: Map<String, Value>,
    },
    Holding {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<String>,
        #[serde(flatten)]
        fields: Map<String, Value>,
    },
    Lot {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<String>,
        #[serde(flatten)]
        fields: Map<String, Value>,
    },
    Allocation {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<String>,
        #[serde(flatten)]
        fields: Map<String, Value>,
    },
    TaxSummary {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<String>,
        #[serde(flatten)]
        fields: Map<String, Value>,
    },
    Sale {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<String>,
        #[serde(flatten)]
        fields: Map<String, Value>,
    },
    SellEstimate {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<String>,
        #[serde(flatten)]
        fields: Map<String, Value>,
    },
    Page {
        route: String,
        title: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        filters: Option<Map<String, Value>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<String>,
    },
}

impl ApiAnchor {
    pub fn kind(&self) -> &'static str {
        match self {
            ApiAnchor::Transaction { .. } => "transaction",
            ApiAnchor::Account { .. } => "account",
            ApiAnchor::BudgetLine { .. } => "budget_line",
            ApiAnchor::ScheduleItem { .. } => "schedule_item",
            ApiAnchor::Chart { .. } => "chart",
            ApiAnchor::Figure { .. } => "figure",
            ApiAnchor::PerformanceBreakdown { .. } => "performance_breakdown",
            ApiAnchor::Holding { .. } => "holding",
            ApiAnchor::Lot { .. } => "lot",
            ApiAnchor::Allocation { .. } => "allocation",
            ApiAnchor::TaxSummary { .. } => "tax_summary",
            ApiAnchor::Sale { .. } => "sale",
            ApiAnchor::SellEstimate { .. } => "sell_estimate",
            ApiAnchor::Page { .. } => "page",
        }
    }

    pub fn label(&self) -> Option<&str> {
        match self {
            ApiAnchor::Transaction { label, .. }
            | ApiAnchor::Account { label, .. }
            | ApiAnchor::BudgetLine { label, .. }
            | ApiAnchor::ScheduleItem { label, .. }
            | ApiAnchor::Chart { label, .. }
            | ApiAnchor::Figure { label, .. }
            | ApiAnchor::PerformanceBreakdown { label, .. }
            | ApiAnchor::Holding { label, .. }
            | ApiAnchor::Lot { label, .. }
            | ApiAnchor::Allocation { label, .. }
            | ApiAnchor::TaxSummary { label, .. }
            | ApiAnchor::Sale { label, .. }
            | ApiAnchor::SellEstimate { label, .. }
            | ApiAnchor::Page { label, .. } => label.as_deref(),
        }
    }

    /// What a chip says when the anchor carries no label of its own.
    pub fn display(&self) -> String {
        match (self.label(), self) {
            (Some(l), _) => super::words::label_words(l),
            (None, ApiAnchor::Page { title, .. }) => title.clone(),
            (None, a) => super::words::field_name(a.kind()),
        }
    }

    /// The transaction this anchor names, if it names one (pins, reference chips).
    pub fn transaction_id(&self) -> Option<&str> {
        match self {
            ApiAnchor::Transaction { transaction_id, .. } => Some(transaction_id),
            _ => None,
        }
    }

    /// The holding this anchor names, if it names one (holding pins, #1341 2c).
    pub fn holding(&self) -> Option<HoldingRef> {
        match self {
            ApiAnchor::Holding { fields, .. } => Some(HoldingRef {
                symbol: fields.get("symbol")?.as_str()?.to_string(),
                account_id: fields
                    .get("account_id")
                    .and_then(|a| a.as_str())
                    .map(String::from),
            }),
            _ => None,
        }
    }
}

/// GET /agent-requests/questions. A missing kind or empty mode offers no suggestions.
#[derive(Debug, Deserialize)]
#[serde(transparent)]
pub struct StartingQuestions(BTreeMap<String, Questions>);

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Questions {
    question: Vec<String>,
    change: Vec<String>,
}

impl StartingQuestions {
    pub fn suggestions<'a>(
        &self,
        mode: Mode,
        mut anchors: impl Iterator<Item = &'a ApiAnchor>,
    ) -> &[String] {
        let Some(first) = anchors.next() else {
            return &[];
        };
        let questions = if anchors.next().is_some() {
            self.0.get("many")
        } else {
            let variant = match first {
                ApiAnchor::Chart { chart, .. } => Some(chart.as_str()),
                ApiAnchor::Allocation { fields, .. } => fields.get("view").and_then(Value::as_str),
                ApiAnchor::TaxSummary { fields, .. } => fields.get("part").and_then(Value::as_str),
                ApiAnchor::Sale { fields, .. }
                    if fields
                        .get("disposition_id")
                        .and_then(Value::as_str)
                        .is_none() =>
                {
                    Some("no_lot")
                }
                ApiAnchor::Lot { fields, .. }
                    if fields.get("lot_id").and_then(Value::as_str).is_none() =>
                {
                    Some("not_in_a_lot")
                }
                _ => None,
            };
            variant
                .and_then(|key| self.0.get(&format!("{}.{key}", first.kind())))
                .or_else(|| self.0.get(first.kind()))
        };
        match (questions, mode) {
            (Some(q), Mode::Question) => &q.question,
            (Some(q), Mode::Change) => &q.change,
            _ => &[],
        }
    }
}

/// `View`: the page the person was on when they asked.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct View {
    pub route: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filters: Option<Map<String, Value>>,
}

/// `POST /agent-requests` (`CreateIn`).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CreateIn {
    pub mode: Mode,
    pub text: String,
    pub anchors: Vec<ApiAnchor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub view: Option<View>,
}

/// `POST /agent-requests/{id}/reply` (`ReplyIn`).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ReplyIn {
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<Mode>,
}

/// `POST /agent-requests/{id}/seen` (`SeenIn`).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SeenIn {
    pub answer_id: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentState {
    /// No agent has ever been heard from: the tools are disabled ("Connect your AI agent").
    Never,
    /// A socket is open or an agent-request call came within five minutes.
    Connected,
    /// Heard from before, not now: asking still works and waits in the queue.
    Disconnected,
}

/// `Summary.agent`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AgentInfo {
    pub state: AgentState,
    pub name: String,
    #[serde(default)]
    pub icon_url: Option<String>,
    #[serde(default)]
    pub last_heard_at: Option<String>,
    #[serde(default)]
    pub token_name: Option<String>,
}

/// `GET /agent-requests/summary`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Summary {
    pub queued: u32,
    pub claimed: u32,
    pub answered_unseen: u32,
    pub agent: AgentInfo,
}

/// `GET /config/agent-ui` (`AgentUiConfigOut`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AgentUiConfig {
    #[serde(default = "yes")]
    pub agent_ui_enabled: bool,
    #[serde(default)]
    pub agent_ui_name: String,
    #[serde(default)]
    pub agent_ui_icon: Option<String>,
    #[serde(default = "seven")]
    pub agent_ui_expire_days: u32,
    pub public_url: String,
}

fn yes() -> bool {
    true
}

fn seven() -> u32 {
    7
}

/// One item of `GET /agent-requests` (`PanelItem` for a person's sign-in; `CompactItem` has the
/// same fields without the last three, so they default).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ThreadItem {
    pub id: String,
    pub mode: Mode,
    pub status: Status,
    #[serde(default)]
    pub kinds: Vec<String>,
    pub created_at: String,
    pub queued_at: String,
    #[serde(default)]
    pub text_preview: Option<String>,
    #[serde(default)]
    pub follow_up: bool,
    #[serde(default)]
    pub transaction_ids: Vec<String>,
    /// The holdings the thread is about (#1341 2c): a symbol, of one account or across them.
    #[serde(default)]
    pub holdings: Vec<HoldingRef>,
    #[serde(default)]
    pub answered_at: Option<String>,
    #[serde(default)]
    pub seen_at: Option<String>,
}

/// A holding a thread names: its symbol and, for one account's holding, the account.
#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
pub struct HoldingRef {
    pub symbol: String,
    #[serde(default)]
    pub account_id: Option<String>,
}

impl ThreadItem {
    pub fn new_answer(&self) -> bool {
        self.status == Status::Answered && self.seen_at.is_none()
    }
}

/// `ResolvedRef`: an entity an answer points at, with the server's label.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ResolvedRef {
    pub kind: String,
    pub id: String,
    pub label: String,
}

/// One entry of a thread (`Entry`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub id: String,
    pub seq: i64,
    pub at: String,
    pub kind: EntryKind,
    #[serde(default)]
    pub author_name: Option<String>,
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub refs: Vec<ResolvedRef>,
    #[serde(default)]
    pub suggested_change: Option<String>,
    #[serde(default)]
    pub mode: Option<Mode>,
    #[serde(default)]
    pub outcome: Option<Outcome>,
}

/// `GET /agent-requests/{id}` (`RequestOut`): one thread.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Thread {
    pub id: String,
    pub mode: Mode,
    pub status: Status,
    #[serde(default)]
    pub kinds: Vec<String>,
    pub created_at: String,
    pub queued_at: String,
    #[serde(default)]
    pub text_preview: Option<String>,
    #[serde(default)]
    pub follow_up: bool,
    #[serde(default)]
    pub anchors: Vec<ApiAnchor>,
    #[serde(default)]
    pub view: Option<View>,
    #[serde(default)]
    pub asker_name: Option<String>,
    #[serde(default)]
    pub claimed_at: Option<String>,
    #[serde(default)]
    pub answered_at: Option<String>,
    #[serde(default)]
    pub outcome: Option<Outcome>,
    #[serde(default)]
    pub seen_at: Option<String>,
    #[serde(default)]
    pub entries: Vec<Entry>,
}

impl Thread {
    /// The newest entry that matches.
    pub fn latest(&self, f: impl Fn(&Entry) -> bool) -> Option<&Entry> {
        self.entries.iter().rev().find(|e| f(e))
    }

    pub fn latest_answer(&self) -> Option<&Entry> {
        self.latest(|e| e.kind == EntryKind::Answer)
    }

    /// The person's newest message (question or reply).
    pub fn latest_person(&self) -> Option<&Entry> {
        self.latest(|e| matches!(e.kind, EntryKind::Question | EntryKind::Reply))
    }

    /// The answer the person has not seen yet, if any (the panel marks it seen on opening).
    pub fn answer_to_see(&self) -> Option<&Entry> {
        if self.status == Status::Answered && self.seen_at.is_none() {
            self.latest_answer()
        } else {
            None
        }
    }

    pub fn closed(&self) -> bool {
        matches!(self.status, Status::Expired | Status::Cleared)
    }

    /// The mode a follow-up starts in: the person's last message's, else the thread's.
    pub fn follow_up_mode(&self) -> Mode {
        self.latest_person()
            .and_then(|e| e.mode)
            .unwrap_or(self.mode)
    }
}

/// `ReportedChange`: one entity the agent says it changed.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ReportedChange {
    pub answer_id: String,
    pub kind: String,
    pub id: String,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub not_found: bool,
    #[serde(default)]
    pub note: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Undo {
    pub tool: String,
    #[serde(default)]
    pub arguments: Map<String, Value>,
}

/// `Record`: one audit row written by the agent's token inside the request's claim windows.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Record {
    pub audit_id: String,
    #[serde(default)]
    pub seq: Option<i64>,
    pub at: String,
    pub entity_type: String,
    #[serde(default)]
    pub entity_id: Option<String>,
    pub action: String,
    #[serde(default)]
    pub before: Option<Map<String, Value>>,
    #[serde(default)]
    pub after: Option<Map<String, Value>>,
    #[serde(default)]
    pub undo: Option<Undo>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EntityKey {
    pub kind: String,
    pub id: String,
}

/// `GET /agent-requests/{id}/changes` (`PanelChangesOut` for a person's sign-in).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Changes {
    #[serde(default)]
    pub reported: Vec<ReportedChange>,
    #[serde(default)]
    pub record: Vec<Record>,
    #[serde(default)]
    pub unreported: Vec<EntityKey>,
    #[serde(default)]
    pub overlap: bool,
    #[serde(default)]
    pub answer_record_counts: BTreeMap<String, u32>,
    #[serde(default)]
    pub active_record_count: Option<u32>,
}

impl Changes {
    /// How many rows an answer changed: the agent's own count, else Purser's record of that
    /// answer's claim window (the web app's rule).
    pub fn count_for_answer(&self, answer_id: &str) -> u32 {
        let reported = self
            .reported
            .iter()
            .filter(|c| c.answer_id == answer_id)
            .count() as u32;
        if reported > 0 {
            reported
        } else {
            self.answer_record_counts
                .get(answer_id)
                .copied()
                .unwrap_or(0)
        }
    }

    /// The thread's total, as "Show what changed" heads it.
    pub fn total(&self) -> usize {
        if self.reported.is_empty() {
            self.record.len()
        } else {
            self.reported.len()
        }
    }

    pub fn is_unreported(&self, kind: &str, id: &str) -> bool {
        self.unreported.iter().any(|u| u.kind == kind && u.id == id)
    }

    /// Every entity named by the agent or by Purser's record, for row highlights.
    pub fn entities(&self) -> Vec<(String, String)> {
        let mut out: Vec<(String, String)> = self
            .reported
            .iter()
            .filter(|c| !c.not_found)
            .map(|c| (c.kind.clone(), c.id.clone()))
            .collect();
        for r in &self.record {
            if let Some(id) = &r.entity_id {
                let key = (r.entity_type.clone(), id.clone());
                if !out.contains(&key) {
                    out.push(key);
                }
            }
        }
        out
    }
}

/// `POST /agent-requests/clear`.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ClearOut {
    pub cleared: u32,
}

// ---- routes -----------------------------------------------------------------------------------

/// Every path the integration reads or writes, built in one place so the fake server, the
/// polling fallback and the live client agree on them byte for byte.
pub mod routes {
    pub const QUESTIONS: &str = "/agent-requests/questions";
    pub const SUMMARY: &str = "/agent-requests/summary";
    pub const CONFIG: &str = "/config/agent-ui";
    pub const CREATE: &str = "/agent-requests";
    pub const CLEAR: &str = "/agent-requests/clear";

    /// The panel's thread list: open threads first, then the rest, newest first.
    pub fn threads(limit: usize, before: Option<&super::ThreadItem>) -> String {
        let mut q = format!("/agent-requests?limit={limit}");
        if let Some(b) = before {
            q.push_str(&format!(
                "&before={}&before_id={}&before_open={}",
                super::encode(&b.created_at),
                b.id,
                b.status.open()
            ));
        }
        q
    }

    /// One page of the transaction pin projection.
    pub fn pins(limit: usize, before: Option<(&str, &str)>) -> String {
        let mut q = format!("/agent-requests?for_pins=true&limit={limit}");
        if let Some((at, id)) = before {
            q.push_str(&format!("&before={}&before_id={id}", super::encode(at)));
        }
        q
    }

    pub fn thread(id: &str) -> String {
        format!("/agent-requests/{id}")
    }

    pub fn changes(id: &str) -> String {
        format!("/agent-requests/{id}/changes")
    }

    pub fn reply(id: &str) -> String {
        format!("/agent-requests/{id}/reply")
    }

    pub fn seen(id: &str) -> String {
        format!("/agent-requests/{id}/seen")
    }

    pub fn resend(id: &str) -> String {
        format!("/agent-requests/{id}/resend")
    }

    pub fn transaction(id: &str) -> String {
        format!("/transactions/{id}")
    }
}

/// Percent-encode a query value (timestamps carry `+` and `:`).
pub fn encode(v: &str) -> String {
    url::form_urlencoded::byte_serialize(v.as_bytes()).collect()
}

/// Decode a JSON body into `T`, naming the read in the error.
pub fn decode<T: for<'de> Deserialize<'de>>(read: &str, body: Value) -> anyhow::Result<T> {
    serde_json::from_value(body).map_err(|e| anyhow::anyhow!("{read}: unexpected answer: {e}"))
}
