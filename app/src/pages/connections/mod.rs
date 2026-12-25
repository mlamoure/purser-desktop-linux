//! Settings › Connections (review findings G4, G5; design P5; the web's
//! `pages/settings/Connections.tsx`, `FeedStatus.tsx`, `Plaid.tsx`, `wizard/MapFeedAccountForm.tsx`).
//!
//! Each provider (SimpleFIN, then Plaid where the server has it on) lists its connections as a
//! table: the connection, its state in a pill, when it last synced, how many accounts it feeds,
//! Sync now and a "⋯" menu (Discovered accounts, Fetch older history…, Re-fetch a date range…,
//! Balance comparison…, Remove connection…). Under it, what needs the person, in words (a bank
//! to sign in to again, the provider's own messages, access refused, an outage repair), and the
//! connection's banks and accounts as one table grouped by bank: a bank account not in Purser yet
//! starts from the server's proposal and is added in place (Add), mapped otherwise (Map…) or
//! ignored. The sync schedule is a line with Change…. Every result is said in the web's words.
//!
//! A member syncs, fetches older history, re-fetches and sees every bank's state; balances,
//! mapping, the comparison basis, the schedule, adding and removing are an administrator's and
//! never read for a member. Credentials are masked and never shown again.

use crate::commands::{
    CommandId, EditItem, OpenItem, OpenMenu, SelectFirst, SelectLast, SelectNext, SelectPrev,
};
use crate::kit::{
    self,
    controls::{self, Kind as ButtonKind, Tone},
    date_field::DateField,
    dialog::Confirm,
    field::{Choice, Field, Opt},
    menu::{At, Item, Menu},
    notice::{self, Notice, error_sentence},
    sheet::{Return, Sheet},
    table::{Align, Column, Row, Table, Width},
    values,
};
use crate::nav::Route;
use crate::net::NetError;
use crate::pages::settings::{self, Line, send, when};
use crate::pages::spending::shared::{Data, Report, on_session_change};
use crate::pages::{Page, ViewState};
use crate::shell::{agent_panel::Anchor, state::AppState};
use crate::ui::{self, PressExt as _};
use gpui::{
    AnyElement, App, Context, Entity, FocusHandle, Focusable, Render, Window, div, prelude::*, rems,
};
use gpui_component::input::{Input, InputState};
use inventory::{BankGroup, Tone as StateTone};
use reqwest::Method;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

pub mod general;
pub mod inventory;
mod map;
pub mod market;

/// The accounts read: hidden ones too, with the day Purser proposes a feed import from.
const ACCOUNTS: &str = "/accounts?include_hidden=true&include_proposed_feed_start=true";

fn s(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}
fn list(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}

/// The providers, as the web lists them (`lib/feedProviders.tsx`).
const SIMPLEFIN_WORDS: &str = "Brings in your banks' and cards' transactions through SimpleFIN \
    Bridge, a subscription you pay SimpleFIN for, not Purser.";
const PLAID_WORDS: &str = "Links a brokerage through your own Plaid account and keys, billed by \
    Plaid, not Purser.";
const PLAID_SOON: &str = "Will link banks, cards and brokerages through your own Plaid account, \
    billed by Plaid.";

const SCHEDULE_HELP: &str = "How often Purser pulls new data from SimpleFIN; the Bridge allows at \
    most 24 fetches per day. An account whose bank balance has not updated for more than \"Stale \
    after\" days is flagged here and to your agent.";
const DST_NOTE: &str = "The time stays the same on the clock when daylight saving starts or ends. \
    A time the clocks skip that night runs an hour later; a time in the repeated hour runs twice.";
const WORKER_NOTE: &str = "This instance runs its scheduler in a separate worker: changes apply \
    when the worker restarts.";
const ADD_HELP: &str = "Create a setup token in SimpleFIN Bridge and paste it here. It works once; \
    Purser trades it for an access link that is stored encrypted.";
const OLDER_HELP: &str = "A new connection starts with about 90 days. Fetching further back may \
    take several runs: the Bridge allows about 24 fetches a day, and how far back a bank goes \
    varies.";
const REFETCH_HELP: &str = "Fetches the range again and imports only what the ledger is missing. \
    Use it for a gap a bank outage left. At most 90 days per run, and the bank serves about 90 \
    days of history; each run uses some of the day's 24 fetches.";
const COMPARISON_HELP: &str = "Some banks leave pending charges out of the balance they report. \
    Purser learns which from each account's sync history and compares on that basis; pin it when \
    the history is short or misleading.";
const COMPARED_NOTE: &str = "\"Compared with Purser\" checks the bank's balance against the Purser \
    account's; a difference is a warning, never a block. Loans and property move to the balance \
    the bank reports, and investment accounts are checked through their holdings.";

const PRESETS: [(&str, &str); 4] = [
    ("hourly", "Every hour"),
    ("every_6h", "Every 6 hours"),
    ("every_12h", "Every 12 hours"),
    ("daily", "Once daily at…"),
];
const BASES: [(&str, &str, &str); 2] = [
    (
        "pending_inclusive",
        "incl. pending",
        "Measured against the ledger balance including pending transactions.",
    ),
    (
        "posted_only",
        "posted only",
        "This bank leaves pending charges out of its balance, so drift is measured against posted \
         transactions only.",
    ),
];

/// A clock time typed as "6:30", "06:30", "6:30 PM" or "18:30", as (hour, minute).
pub fn parse_clock(text: &str) -> Option<(u64, u64)> {
    let t = text.trim().to_ascii_lowercase().replace(' ', "");
    let (digits, pm) = if let Some(d) = t.strip_suffix("pm") {
        (d.to_string(), Some(true))
    } else if let Some(d) = t.strip_suffix("am") {
        (d.to_string(), Some(false))
    } else {
        (t, None)
    };
    let (h, m) = digits.split_once(':').unwrap_or((&digits, "0"));
    let (mut h, m): (u64, u64) = (h.parse().ok()?, m.parse().ok()?);
    if m > 59 {
        return None;
    }
    match pm {
        Some(pm) => {
            if !(1..=12).contains(&h) {
                return None;
            }
            h = (h % 12) + if pm { 12 } else { 0 };
        }
        None if h > 23 => return None,
        None => {}
    }
    Some((h, m))
}

/// "4 imported" result of Fetch older history, in the web's words.
pub fn backfill_words(r: &Value) -> String {
    let mut out = format!(
        "Fetched {}",
        values::plural(
            r["windows_fetched"].as_i64().unwrap_or(0),
            "window",
            "windows"
        )
    );
    if let Some(d) = r["coverage_start"].as_str().filter(|d| !d.is_empty()) {
        out.push_str(&format!(" back to {}", values::date(d)));
    }
    out.push_str(&format!(
        " — {} imported. {}",
        r["imported"].as_i64().unwrap_or(0),
        if r["backfill_complete"] == true {
            "All available history fetched."
        } else {
            "Run again to continue."
        }
    ));
    if let Some(overlap) = r["qif_overlap"].as_object().filter(|o| !o.is_empty()) {
        let parts: Vec<String> = overlap
            .iter()
            .map(|(path, n)| format!("{} ({n})", values::path_leaf(path)))
            .collect();
        out.push_str(&format!(
            " Manual QIF rows overlap this backfilled range and may be duplicates: {}.",
            parts.join(", ")
        ));
    }
    out
}

/// The result of Re-fetch a date range, in the web's words.
pub fn refetch_words(r: &Value) -> String {
    let n = list(&r["accounts"]).len() as i64;
    format!(
        "{} to {}: {} imported, {} already in the ledger ({}).",
        values::date(s(&r["start"])),
        values::date(s(&r["end"])),
        r["imported"].as_i64().unwrap_or(0),
        r["skipped"].as_i64().unwrap_or(0),
        values::plural(n, "account", "accounts")
    )
}

/// What a Sync now recovered from an outage, or why it could not yet (the web's `GapRepairNote`).
pub fn gap_repair_words(r: &Value) -> Option<(bool, String)> {
    if !r.is_object() {
        return None;
    }
    let accounts: Vec<String> = list(&r["accounts"])
        .iter()
        .map(|a| values::path_leaf(s(a)))
        .collect();
    let accounts = accounts.join(", ");
    let range = format!(
        "{} to {}",
        values::date(s(&r["start"])),
        values::date(s(&r["end"]))
    );
    if let Some(why) = r["deferred"].as_str() {
        return Some((
            false,
            format!(
                "{accounts} came back from an outage; re-fetching {range} is postponed ({}) and runs on the next sync.",
                if why == "rate_budget" {
                    "today's fetch budget is spent"
                } else {
                    "the fetch failed"
                }
            ),
        ));
    }
    let n = r["imported"].as_i64().unwrap_or(0);
    let mut out = format!(
        "Recovered from an outage: re-fetched {range} for {accounts}, {}.",
        values::plural(n, "transaction imported", "transactions imported")
    );
    if let Some(d) = r["unreachable_before"].as_str().filter(|d| !d.is_empty()) {
        out.push_str(&format!(
            " Rows before {} are beyond the bank's reach; import them from a QIF or CSV file.",
            values::date(d)
        ));
    }
    Some((true, out))
}

/// What a Plaid link's session says, in the web's words (`PlaidLinkStatus`).
pub fn plaid_link_words(session: &Value) -> String {
    let name = s(&session["institution"]);
    let inst = if name.is_empty() {
        "the institution"
    } else {
        name
    };
    match s(&session["state"]) {
        "waiting" => format!(
            "You sign in on Plaid's or your bank's own page; Purser never sees your password. \
             The link works until {}.",
            when(s(&session["expires_at"]))
        ),
        "linked" => format!("Linked {inst}: its accounts are below, ready to map."),
        "repaired" => format!("Repaired {inst}: it syncs again."),
        "exited" => "The link was closed before it finished. Nothing was linked.".into(),
        "expired" => {
            "The link expired before it finished. Start a new one when you are ready.".into()
        }
        "duplicate" => format!(
            "{} is already linked: use Repair on it instead.",
            if name.is_empty() { "This login" } else { name }
        ),
        "failed" => match s(&session["outcome"]) {
            "" => "The link failed.".into(),
            o => format!("The link failed ({o})."),
        },
        other => format!("The link ended: {other}."),
    }
}

fn hosted_link(text: &str) -> bool {
    url::Url::parse(text).is_ok_and(|url| {
        url.scheme() == "https"
            && url.host_str() == Some("secure.plaid.com")
            && url.port().is_none()
            && url.username().is_empty()
            && url.password().is_none()
    })
}

/// Whether the server has Plaid switched on, from its `/config`.
pub fn plaid_enabled(config: &Value) -> bool {
    config["plaid_enabled"] == Value::Bool(true)
}

#[derive(Clone, Debug, PartialEq)]
enum Edit {
    Add,
    Schedule,
    Refetch(String),
    Comparison(String),
    /// Map a bank account: the connection and the account's external id.
    Map(String, String),
    PlaidKeys,
}

#[derive(Clone, Debug, PartialEq)]
enum Ask {
    Backfill(String),
    Remove(String),
    PlaidLink,
    PlaidRemoveKeys,
}

#[derive(Clone, Debug, PartialEq)]
enum MenuItem {
    Discovered,
    Older,
    Refetch,
    Comparison,
    Repair,
    Remove,
    Add,
    Map,
    Ignore,
    Track,
}

/// What a menu belongs to.
#[derive(Clone, Debug, PartialEq)]
enum MenuOf {
    Connection(String),
    /// A bank account: its connection and external id.
    Account(String, String),
}

struct Form {
    edit: Edit,
    inputs: Vec<Entity<InputState>>,
    choices: Vec<Choice>,
    dates: Vec<Entity<DateField>>,
    /// Re-fetch: the accounts chosen (none: all). Map: starting from the bank's balance.
    chosen: BTreeSet<String>,
    flag: bool,
    error: Option<String>,
    busy: bool,
}

/// Where a result is said.
#[derive(Clone, Debug, PartialEq)]
enum Place {
    Page,
    Schedule,
    Connection(String),
    Plaid,
}

/// What Connections keeps for Back and Forward: the focused connection and account row.
struct View(usize, usize);

pub struct ConnectionsPage {
    state: Entity<AppState>,
    focus: FocusHandle,
    accounts_focus: FocusHandle,
    sheet_focus: FocusHandle,
    confirm_focus: FocusHandle,
    back: Return,
    data: Data,
    /// An administrator's discovery rows, by connection.
    discovered: BTreeMap<String, Result<Vec<Value>, NetError>>,
    conn: usize,
    account: usize,
    form: Option<Form>,
    ask: Option<Ask>,
    menu: Option<(MenuOf, Menu<MenuItem>)>,
    results: Vec<(Place, bool, String)>,
    syncing: BTreeSet<String>,
    /// The latest Plaid link session this page started or checked.
    link: Option<Value>,
    removed: Option<Vec<String>>,
    anchors: settings::Anchors,
}

impl Report for ConnectionsPage {
    fn reads(&mut self) -> &mut Data {
        &mut self.data
    }
    fn changed(&mut self, key: &str, cx: &mut Context<Self>) {
        match key {
            "connections" => self.discover(cx),
            "config" if plaid_enabled(self.data.get("config")) && !self.data.answered("plaid") => {
                self.data.watch("plaid", "/plaid", cx)
            }
            _ => {}
        }
    }
}

impl ConnectionsPage {
    pub fn new(state: Entity<AppState>, _: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut page = ConnectionsPage {
            state: state.clone(),
            focus: cx.focus_handle().tab_stop(true),
            accounts_focus: cx.focus_handle().tab_stop(true),
            sheet_focus: cx.focus_handle(),
            confirm_focus: cx.focus_handle(),
            back: Return::default(),
            data: Data::default(),
            discovered: BTreeMap::new(),
            conn: 0,
            account: 0,
            form: None,
            ask: None,
            menu: None,
            results: Vec::new(),
            syncing: BTreeSet::new(),
            link: None,
            removed: None,
            anchors: Default::default(),
        };
        on_session_change(&state, cx, |p: &mut Self| {
            p.data.clear();
            p.discovered.clear();
            p.form = None;
            p.ask = None;
            p.results.clear();
        });
        cx.observe_global::<crate::reads::Reads>(|p, cx| p.watch(cx))
            .detach();
        settings::on_admin(cx, Self::watch_admin);
        page.watch(cx);
        page
    }

    fn admin(&self, cx: &App) -> bool {
        settings::is_admin(cx)
    }

    fn watch(&mut self, cx: &mut Context<Self>) {
        self.data.watch("connections", "/connections", cx);
        self.data.watch("inventory", "/connections/inventory", cx);
        // A new source: every read again.
        self.data.remove("config");
        self.watch_admin(cx);
    }

    /// The administrator's reads (the schedule and Plaid settings, what the banks report).
    fn watch_admin(&mut self, cx: &mut Context<Self>) {
        if self.admin(cx) && !self.data.watches("config") {
            self.data.watch("config", "/config", cx);
            self.data.watch("accounts", ACCOUNTS, cx);
            self.discover(cx);
        }
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        for path in [
            "/connections",
            "/connections/inventory",
            ACCOUNTS,
            "/accounts",
            "/config",
            "/plaid",
        ] {
            crate::reads::refresh(path, cx);
        }
        self.discover(cx);
    }

    /// Read each fetched connection's discovery rows (an administrator's, decision 149).
    fn discover(&mut self, cx: &mut Context<Self>) {
        if !self.admin(cx) {
            return;
        }
        let Some(api) = self.state.read(cx).api.clone() else {
            return;
        };
        let ids: Vec<String> = self
            .connections()
            .iter()
            .filter(|c| c["status"] != "disabled" && !s(&c["last_fetch_at"]).is_empty())
            .map(|c| s(&c["id"]).to_string())
            .collect();
        for id in ids {
            let api = api.clone();
            let path = format!("/connections/{id}/discovered");
            let rx = crate::net::spawn(async move { api.get_json::<Value>(&path).await });
            cx.spawn(async move |weak, cx| {
                let answer = rx.recv().await;
                weak.update(cx, |p, cx| {
                    let rows = match answer {
                        Ok(Ok(v)) => Ok(list(&v).to_vec()),
                        Ok(Err(e)) => Err(e),
                        Err(e) => Err(NetError::Other(e.to_string())),
                    };
                    p.discovered.insert(id, rows);
                    cx.notify();
                })
                .ok();
            })
            .detach();
        }
    }

    fn connections(&self) -> &[Value] {
        list(self.data.get("connections"))
    }

    fn connection(&self, id: &str) -> Option<&Value> {
        self.connections().iter().find(|c| s(&c["id"]) == id)
    }

    /// The inventory of a connection (by id, else by its place among the enabled ones).
    fn inventory_of(&self, c: &Value) -> &Value {
        let inv = list(self.data.get("inventory"));
        if let Some(i) = inv.iter().find(|i| s(&i["connection_id"]) == s(&c["id"])) {
            return i;
        }
        let enabled: Vec<&Value> = self
            .connections()
            .iter()
            .filter(|c| c["status"] != "disabled")
            .collect();
        let at = enabled.iter().position(|e| s(&e["id"]) == s(&c["id"]));
        let unlabeled: Vec<&Value> = inv
            .iter()
            .filter(|i| s(&i["connection_id"]).is_empty())
            .collect();
        at.and_then(|at| unlabeled.get(at).copied())
            .unwrap_or(&Value::Null)
    }

    fn discovered_of(&self, id: &str) -> &[Value] {
        match self.discovered.get(id) {
            Some(Ok(rows)) => rows,
            _ => &[],
        }
    }

    fn groups(&self, c: &Value) -> Vec<BankGroup> {
        inventory::bank_groups(self.inventory_of(c), self.discovered_of(s(&c["id"])))
    }

    /// The live connections in the order the table lists them.
    fn rows(&self) -> Vec<&Value> {
        let mut rows: Vec<&Value> = self.connections().iter().collect();
        rows.sort_by_key(|c| (c["provider"] != "simplefin", c["status"] == "disabled"));
        rows
    }

    fn focused_id(&self) -> Option<String> {
        self.rows().get(self.conn).map(|c| s(&c["id"]).to_string())
    }

    fn say(&mut self, place: Place, ok: bool, words: impl Into<String>) {
        self.results.retain(|(p, ..)| *p != place);
        self.results.push((place, ok, words.into()));
    }

    fn said(&self, place: &Place) -> Option<AnyElement> {
        self.results
            .iter()
            .find(|(p, ..)| p == place)
            .map(|(p, ok, words)| {
                let id = format!("result-{p:?}");
                if *ok {
                    Notice::success(id, words.clone()).into_any_element()
                } else {
                    Notice::error(id, words.clone()).into_any_element()
                }
            })
    }

    // ---- actions ------------------------------------------------------------------------------

    fn sync(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        if !self.syncing.insert(id.clone()) {
            return;
        }
        cx.notify();
        let place = Place::Connection(id.clone());
        send(
            &self.state,
            Method::POST,
            format!("/connections/{id}/sync"),
            None,
            window,
            cx,
            move |p: &mut Self, answer, _, cx| {
                p.syncing.remove(&id);
                match answer {
                    Ok(v) => {
                        let entries: Vec<crate::accounts::SyncEntry> =
                            serde_json::from_value(v.clone()).unwrap_or_default();
                        let line = crate::accounts::sync_line(&entries);
                        p.say(place.clone(), line.failed.is_empty(), line.text());
                        if let Some((ok, words)) = gap_repair_words(&v[0]["gap_repair"]) {
                            p.results.push((place, ok, words));
                        }
                    }
                    Err(e) => p.say(place, false, error_sentence(&e).0),
                }
                p.refresh(cx);
            },
        );
    }

    fn backfill(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        let place = Place::Connection(id.clone());
        send(
            &self.state,
            Method::POST,
            format!("/connections/{id}/backfill"),
            Some(json!({"windows": 8})),
            window,
            cx,
            move |p: &mut Self, answer, _, cx| {
                match answer {
                    Ok(r) => p.say(place, true, backfill_words(&r)),
                    Err(e) => p.say(place, false, error_sentence(&e).0),
                }
                p.refresh(cx);
            },
        );
    }

    fn remove(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        let plaid = self
            .connection(&id)
            .is_some_and(|c| c["provider"] == "plaid");
        let path = if plaid {
            format!("/plaid/connections/{id}/remove")
        } else {
            format!("/connections/{id}/remove")
        };
        send(
            &self.state,
            Method::POST,
            path,
            Some(json!({"confirm": true})),
            window,
            cx,
            move |p: &mut Self, answer, _, cx| {
                match answer {
                    Ok(r) => {
                        p.removed = Some(
                            list(&r["unmapped_accounts"])
                                .iter()
                                .map(|a| values::path_leaf(s(a)))
                                .collect(),
                        );
                    }
                    Err(e) => p.say(Place::Connection(id), false, error_sentence(&e).0),
                }
                p.refresh(cx);
            },
        );
    }

    fn ignore(
        &mut self,
        conn: String,
        external: String,
        ignored: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        send(
            &self.state,
            Method::POST,
            format!("/connections/{conn}/ignore"),
            Some(json!({"external_id": external, "ignored": ignored})),
            window,
            cx,
            move |p: &mut Self, answer, _, cx| {
                if let Err(e) = answer {
                    p.say(Place::Connection(conn), false, error_sentence(&e).0);
                }
                p.refresh(cx);
            },
        );
    }

    /// Add a bank account as the server proposes it (or with the sheet's values).
    fn map_account(
        &mut self,
        conn: String,
        row: Value,
        values: Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (_, facts) = map::targets(list(self.data.get("accounts")), s(&row["currency"]));
        let body = match map::request(&values, s(&row["external_id"]), s(&row["currency"]), &facts)
        {
            Ok(b) => b,
            Err(e) => {
                self.fail(e, cx);
                return;
            }
        };
        if let Some(f) = &mut self.form {
            f.busy = true;
        }
        let name = map::bank_name(&row).to_string();
        send(
            &self.state,
            Method::POST,
            format!("/connections/{conn}/map"),
            Some(body),
            window,
            cx,
            move |p: &mut Self, answer, window, cx| {
                match answer {
                    Ok(_) => {
                        if p.form.is_some() {
                            p.form = None;
                            p.back.restore(&p.accounts_focus, window, cx);
                        }
                        p.say(
                            Place::Connection(conn),
                            true,
                            format!("Added {name}. Its fetched transactions are imported."),
                        );
                    }
                    Err(e) if p.form.is_some() => p.fail(error_sentence(&e).0, cx),
                    Err(e) => p.say(Place::Connection(conn), false, error_sentence(&e).0),
                }
                p.refresh(cx);
            },
        );
    }

    fn start_values(row: &Value) -> Value {
        let start = map::start(row);
        json!({"target": "create", "name": start.name, "type": start.kind, "path": start.path,
               "starting_balance": if start.starting_balance { "true" } else { "false" },
               "feed_start": ""})
    }

    fn set_basis(
        &mut self,
        account_id: String,
        basis: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let value = if basis == "auto" {
            Value::Null
        } else {
            json!(basis)
        };
        send(
            &self.state,
            Method::PATCH,
            format!("/accounts/{account_id}"),
            Some(json!({"drift_basis_override": value})),
            window,
            cx,
            |p: &mut Self, answer, _, cx| {
                if let Err(e) = answer {
                    p.fail(error_sentence(&e).0, cx);
                }
                p.refresh(cx);
            },
        );
    }

    fn plaid_call(
        &mut self,
        method: Method,
        path: String,
        body: Option<Value>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let link = path.starts_with("/plaid/links");
        let testing = path.ends_with("/keys/test");
        let removing = method == Method::DELETE;
        send(
            &self.state,
            method,
            path,
            body,
            window,
            cx,
            move |p: &mut Self, answer, _, cx| {
                match answer {
                    Ok(v) if link => p.link = Some(v),
                    Ok(v) if testing => {
                        if v["ok"] == true {
                            p.say(Place::Plaid, true, "Plaid accepted these keys.");
                        } else {
                            p.say(
                                Place::Plaid,
                                false,
                                format!(
                                    "Plaid refused these keys{}.",
                                    match s(&v["reason"]) {
                                        "" => String::new(),
                                        r => format!(": {r}"),
                                    }
                                ),
                            );
                        }
                    }
                    Ok(_) if removing => p.say(Place::Plaid, true, "Keys removed."),
                    Ok(_) => p.say(Place::Plaid, true, "Saved."),
                    Err(e) => p.say(Place::Plaid, false, error_sentence(&e).0),
                }
                p.refresh(cx);
            },
        );
    }

    fn open_link(&mut self, url: String, cx: &mut Context<Self>) {
        if !hosted_link(&url) {
            self.say(
                Place::Plaid,
                false,
                "The server returned an unexpected Plaid address.",
            );
            cx.notify();
            return;
        }
        let rx = crate::net::spawn(async move { crate::desktop::open_uri(&url).await.is_ok() });
        cx.spawn(async move |weak, cx| {
            let ok = rx.recv().await.unwrap_or(false);
            weak.update(cx, |p, cx| {
                if !ok {
                    p.say(Place::Plaid, false, "Could not open Plaid in your browser.");
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    // ---- sheets -------------------------------------------------------------------------------

    fn open(&mut self, edit: Edit, window: &mut Window, cx: &mut Context<Self>) {
        self.back.remember(window, cx);
        let text = |value: &str, masked: bool, window: &mut Window, cx: &mut Context<Self>| {
            let value = value.to_string();
            cx.new(|cx| {
                let mut i = InputState::new(window, cx).masked(masked);
                i.set_value(value, window, cx);
                i
            })
        };
        let notify = |_: &mut Self, _: String, _: &mut Window, cx: &mut Context<Self>| cx.notify();
        let mut form = Form {
            edit: edit.clone(),
            inputs: vec![],
            choices: vec![],
            dates: vec![],
            chosen: BTreeSet::new(),
            flag: false,
            error: None,
            busy: false,
        };
        let today = crate::bills::dates::today();
        match &edit {
            Edit::Add => form.inputs.push(text("", true, window, cx)),
            Edit::Schedule => {
                let v = &self.data.get("config")["values"];
                let sync = &v["sync_schedule"];
                form.choices.push(Choice::new(
                    Opt::list(&PRESETS),
                    match s(&sync["preset"]) {
                        "" => "daily",
                        p => p,
                    },
                    false,
                    window,
                    cx,
                    notify,
                ));
                let clock = inventory::clock(
                    sync["hour"].as_u64().unwrap_or(6),
                    sync["minute"].as_u64().unwrap_or(30),
                );
                form.inputs.push(text(&clock, false, window, cx));
                let days = v["feed_stale_days"]
                    .as_u64()
                    .map(|d| d.to_string())
                    .unwrap_or_default();
                form.inputs.push(text(&days, false, window, cx));
            }
            Edit::Refetch(_) => {
                let start = kit::date_field::step(&today, -30).unwrap_or(today.clone());
                for (label, day) in [("From", start), ("To", today.clone())] {
                    let t = today.clone();
                    form.dates
                        .push(cx.new(|cx| DateField::new(label, Some(day), &t, window, cx)));
                }
            }
            Edit::Comparison(conn) => {
                for row in self.comparison_rows(conn) {
                    let pinned = row["drift_basis_pinned"] == true;
                    let value = if pinned {
                        s(&row["drift_basis"]).to_string()
                    } else {
                        "auto".into()
                    };
                    let account = s(&row["mapped_account_id"]).to_string();
                    form.choices.push(Choice::new(
                        basis_options(&row),
                        &value,
                        false,
                        window,
                        cx,
                        move |p: &mut Self, v, w, cx| p.set_basis(account.clone(), v, w, cx),
                    ));
                }
            }
            Edit::Map(conn, external) => {
                let row = self
                    .discovered_row(conn, external)
                    .cloned()
                    .unwrap_or(Value::Null);
                let start = map::start(&row);
                let (targets, _) =
                    map::targets(list(self.data.get("accounts")), s(&row["currency"]));
                let mut choices = vec![Opt::new("create", "A new Purser account")];
                choices.extend(targets.into_iter().map(|(id, words)| Opt::new(id, words)));
                form.choices
                    .push(Choice::new(choices, "create", true, window, cx, notify));
                form.choices.push(Choice::new(
                    map::TYPES.iter().map(|(k, l)| Opt::new(*k, *l)).collect(),
                    &start.kind,
                    false,
                    window,
                    cx,
                    notify,
                ));
                form.inputs.push(text(&start.name, false, window, cx));
                form.inputs.push(text(&start.path, false, window, cx));
                let t = today.clone();
                form.dates.push(
                    cx.new(|cx| DateField::new("Import transactions from", None, &t, window, cx)),
                );
                form.flag = start.starting_balance;
            }
            Edit::PlaidKeys => {
                let env = s(&self.data.get("plaid")["environment"]);
                form.choices.push(Choice::new(
                    Opt::list(&[("sandbox", "Sandbox"), ("production", "Production")]),
                    if env.is_empty() { "sandbox" } else { env },
                    false,
                    window,
                    cx,
                    notify,
                ));
                form.inputs.push(text("", true, window, cx));
                form.inputs.push(text("", true, window, cx));
            }
        }
        if let Some(i) = form.inputs.first() {
            i.update(cx, |i, cx| i.focus(window, cx));
        } else if let Some(c) = form.choices.first() {
            c.focus(window, cx);
        } else if let Some(d) = form.dates.first() {
            let d = d.clone();
            d.update(cx, |d, cx| d.focus(window, cx));
        } else {
            window.focus(&self.sheet_focus, cx);
        }
        self.form = Some(form);
        cx.notify();
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.form = None;
        self.back.restore(&self.focus, window, cx);
        cx.notify();
    }

    fn fail(&mut self, e: String, cx: &mut Context<Self>) {
        if let Some(f) = &mut self.form {
            f.error = Some(e);
            f.busy = false;
        }
        cx.notify();
    }

    fn input(&self, i: usize, cx: &App) -> String {
        self.form
            .as_ref()
            .and_then(|f| f.inputs.get(i))
            .map(|e| e.read(cx).value().trim().to_string())
            .unwrap_or_default()
    }

    fn choice(&self, i: usize, cx: &App) -> String {
        self.form
            .as_ref()
            .and_then(|f| f.choices.get(i))
            .and_then(|c| c.value(cx))
            .unwrap_or_default()
    }

    fn discovered_row(&self, conn: &str, external: &str) -> Option<&Value> {
        self.discovered_of(conn)
            .iter()
            .find(|d| s(&d["external_id"]) == external)
    }

    fn comparison_rows(&self, conn: &str) -> Vec<Value> {
        self.discovered_of(conn)
            .iter()
            .filter(|d| !d["ledger_balance"].is_null() && !d["mapped_account_id"].is_null())
            .cloned()
            .collect()
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(form) = &self.form else { return };
        if form.busy {
            return;
        }
        let edit = form.edit.clone();
        match edit {
            Edit::Add => {
                let token = self.input(0, cx);
                if token.is_empty() {
                    return self.fail("Paste the setup token from SimpleFIN Bridge.".into(), cx);
                }
                self.submit(
                    Method::POST,
                    "/connections".into(),
                    json!({"setup_token": token}),
                    Place::Page,
                    "Connected. Its accounts appear here after the first sync.",
                    window,
                    cx,
                );
            }
            Edit::Schedule => {
                let preset = self.choice(0, cx);
                let mut schedule = json!({"preset": preset});
                if preset == "daily" {
                    let Some((h, m)) = parse_clock(&self.input(0, cx)) else {
                        return self.fail("Enter a time of day, such as 6:30 AM.".into(), cx);
                    };
                    schedule["hour"] = json!(h);
                    schedule["minute"] = json!(m);
                }
                let days = match self
                    .input(1, cx)
                    .parse::<u32>()
                    .ok()
                    .filter(|d| (1..=90).contains(d))
                {
                    Some(d) => d,
                    None => {
                        return self.fail(
                            "Stale after must be a whole number of days from 1 to 90.".into(),
                            cx,
                        );
                    }
                };
                self.submit(
                    Method::PUT,
                    "/config".into(),
                    json!({"sync_schedule": schedule, "feed_stale_days": days}),
                    Place::Schedule,
                    "Saved.",
                    window,
                    cx,
                );
            }
            Edit::Refetch(conn) => {
                let days: Vec<Result<Option<String>, String>> =
                    form.dates.iter().map(|d| d.read(cx).current(cx)).collect();
                let (start, end) = match (&days[0], &days[1]) {
                    (Ok(Some(a)), Ok(Some(b))) => (a.clone(), b.clone()),
                    (Err(e), _) | (_, Err(e)) => return self.fail(e.clone(), cx),
                    _ => {
                        return self.fail(
                            "Choose the first and the last day to fetch again.".into(),
                            cx,
                        );
                    }
                };
                let mut body = json!({"start": start, "end": end});
                if !form.chosen.is_empty() {
                    body["accounts"] = json!(form.chosen.iter().collect::<Vec<_>>());
                }
                if let Some(f) = &mut self.form {
                    f.busy = true;
                    f.error = None;
                }
                send(
                    &self.state,
                    Method::POST,
                    format!("/connections/{conn}/refetch"),
                    Some(body),
                    window,
                    cx,
                    move |p: &mut Self, answer, window, cx| {
                        match answer {
                            Ok(r) => {
                                p.form = None;
                                p.back.restore(&p.focus, window, cx);
                                p.say(Place::Connection(conn), true, refetch_words(&r));
                            }
                            Err(e) => p.fail(error_sentence(&e).0, cx),
                        }
                        p.refresh(cx);
                    },
                );
            }
            Edit::Comparison(_) => self.close(window, cx),
            Edit::Map(conn, external) => {
                let Some(row) = self.discovered_row(&conn, &external).cloned() else {
                    return self.close(window, cx);
                };
                let feed_start = match form.dates[0].read(cx).current(cx) {
                    Ok(d) => d.unwrap_or_default(),
                    Err(e) => return self.fail(e, cx),
                };
                let values = json!({
                    "target": self.choice(0, cx),
                    "type": self.choice(1, cx),
                    "name": self.input(0, cx),
                    "path": self.input(1, cx),
                    "feed_start": feed_start,
                    "starting_balance": if form.flag { "true" } else { "false" },
                });
                self.map_account(conn, row, values, window, cx);
            }
            Edit::PlaidKeys => {
                let (id, secret) = (self.input(0, cx), self.input(1, cx));
                if id.is_empty() || secret.is_empty() {
                    return self.fail("Enter both the client ID and the secret.".into(), cx);
                }
                let body =
                    json!({"environment": self.choice(0, cx), "client_id": id, "secret": secret});
                self.submit(
                    Method::PUT,
                    "/plaid/keys".into(),
                    body,
                    Place::Plaid,
                    "Saved.",
                    window,
                    cx,
                );
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn submit(
        &mut self,
        method: Method,
        path: String,
        body: Value,
        place: Place,
        words: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let private = matches!(
            self.form.as_ref().map(|f| &f.edit),
            Some(Edit::Add | Edit::PlaidKeys)
        );
        if let Some(f) = &mut self.form {
            f.busy = true;
            f.error = None;
        }
        cx.notify();
        send(
            &self.state,
            method,
            path,
            Some(body),
            window,
            cx,
            move |p: &mut Self, answer, window, cx| {
                match answer {
                    Ok(_) => {
                        p.form = None;
                        p.back.restore(&p.focus, window, cx);
                        p.say(place, true, words);
                    }
                    // A credential's refusal never repeats what was typed.
                    Err(e) if private => p.fail(
                        match e {
                            NetError::Status(..) if !notice::must_sign_in_again(&e) => {
                                "The server refused it. Check what you pasted and try again.".into()
                            }
                            e => error_sentence(&e).0,
                        },
                        cx,
                    ),
                    Err(e) => p.fail(error_sentence(&e).0, cx),
                }
                p.refresh(cx);
            },
        );
    }

    // ---- menus and confirmations --------------------------------------------------------------

    fn connection_menu(&self, id: &str, cx: &App) -> Vec<Item<MenuItem>> {
        let Some(c) = self.connection(id) else {
            return vec![];
        };
        let admin = self.admin(cx);
        let refetch = c["supports_refetch"] != false;
        let plaid = c["provider"] == "plaid";
        let mut items = vec![];
        if c["status"] == "disabled" {
            return items;
        }
        if admin {
            items.push(Item::new(
                MenuItem::Discovered,
                "discovered",
                "Discovered accounts",
            ));
        }
        if refetch {
            items.push(
                Item::new(MenuItem::Older, "older", "Fetch older history…")
                    .hint((c["backfill_complete"] == true).then_some("All history fetched")),
            );
            items.push(Item::new(
                MenuItem::Refetch,
                "refetch",
                "Re-fetch a date range…",
            ));
        }
        if admin && !self.comparison_rows(id).is_empty() {
            items.push(Item::new(
                MenuItem::Comparison,
                "comparison",
                "Balance comparison…",
            ));
        }
        if admin && plaid && plaid_enabled(self.data.get("config")) {
            items.push(Item::new(MenuItem::Repair, "repair", "Repair…"));
        }
        if admin
            && (c["provider"] == "simplefin" || (plaid && plaid_enabled(self.data.get("config"))))
        {
            items.push(Item::new(MenuItem::Remove, "remove", "Remove connection…").destructive());
        }
        items
    }

    fn account_menu(&self, conn: &str, external: &str, cx: &App) -> Vec<Item<MenuItem>> {
        if !self.admin(cx) {
            return vec![];
        }
        let Some(d) = self.discovered_row(conn, external) else {
            return vec![];
        };
        if !d["mapped_account_id"].is_null() {
            return vec![];
        }
        if d["ignored"] == true {
            return vec![Item::new(MenuItem::Track, "track", "Track again")];
        }
        let start = map::start(d);
        vec![
            Item::new(MenuItem::Add, "add", format!("Add as {}", start.name)),
            Item::new(MenuItem::Map, "map", "Map…"),
            Item::new(MenuItem::Ignore, "ignore", "Ignore").group(),
        ]
    }

    fn open_menu(
        &mut self,
        of: MenuOf,
        at: Option<At>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (items, name) = match &of {
            MenuOf::Connection(id) => (
                self.connection_menu(id, cx),
                self.connection(id)
                    .map(|c| crate::accounts::provider_name(s(&c["provider"])))
                    .unwrap_or_default(),
            ),
            MenuOf::Account(conn, ext) => (
                self.account_menu(conn, ext, cx),
                self.discovered_row(conn, ext)
                    .map(|d| map::bank_name(d).to_string())
                    .unwrap_or_default(),
            ),
        };
        if items.is_empty() {
            return;
        }
        let key = match &of {
            MenuOf::Connection(id) => format!("conn-{id}"),
            MenuOf::Account(conn, ext) => format!("acct-{conn}-{ext}"),
        };
        let at = at.unwrap_or_else(|| settings::below(&self.anchors, &key, window));
        let menu = Menu::open(items, at, window, cx)
            .named("connection-menu", format!("More actions for {name}"));
        self.menu = Some((of, menu));
        cx.notify();
    }

    fn close_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((_, m)) = self.menu.take() {
            m.close(&self.focus, window, cx);
        }
        cx.notify();
    }

    fn choose(&mut self, item: MenuItem, window: &mut Window, cx: &mut Context<Self>) {
        let Some((of, menu)) = self.menu.take() else {
            return;
        };
        menu.close(&self.focus, window, cx);
        match (of, item) {
            (MenuOf::Connection(id), MenuItem::Discovered) => {
                self.discover(cx);
                window.focus(&self.accounts_focus, cx);
                let _ = id;
            }
            (MenuOf::Connection(id), MenuItem::Older) => self.ask(Ask::Backfill(id), window, cx),
            (MenuOf::Connection(id), MenuItem::Refetch) => self.open(Edit::Refetch(id), window, cx),
            (MenuOf::Connection(id), MenuItem::Comparison) => {
                self.open(Edit::Comparison(id), window, cx)
            }
            (MenuOf::Connection(id), MenuItem::Repair) => self.plaid_call(
                Method::POST,
                "/plaid/links".into(),
                Some(json!({"purpose": "repair", "connection_id": id})),
                window,
                cx,
            ),
            (MenuOf::Connection(id), MenuItem::Remove) => self.ask(Ask::Remove(id), window, cx),
            (MenuOf::Account(conn, ext), MenuItem::Add) => {
                if let Some(row) = self.discovered_row(&conn, &ext).cloned() {
                    let v = Self::start_values(&row);
                    self.map_account(conn, row, v, window, cx);
                }
            }
            (MenuOf::Account(conn, ext), MenuItem::Map) => {
                self.open(Edit::Map(conn, ext), window, cx)
            }
            (MenuOf::Account(conn, ext), MenuItem::Ignore) => {
                self.ignore(conn, ext, true, window, cx)
            }
            (MenuOf::Account(conn, ext), MenuItem::Track) => {
                self.ignore(conn, ext, false, window, cx)
            }
            _ => {}
        }
    }

    fn ask(&mut self, ask: Ask, window: &mut Window, cx: &mut Context<Self>) {
        self.back.remember(window, cx);
        self.ask = Some(ask);
        window.focus(&self.confirm_focus, cx);
        cx.notify();
    }

    fn answer(&mut self, yes: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ask) = self.ask.take() else { return };
        self.back.restore(&self.focus, window, cx);
        cx.notify();
        if !yes {
            return;
        }
        match ask {
            Ask::Backfill(id) => self.backfill(id, window, cx),
            Ask::Remove(id) => self.remove(id, window, cx),
            Ask::PlaidLink => self.plaid_call(
                Method::POST,
                "/plaid/links".into(),
                Some(json!({"purpose": "new", "confirm": true})),
                window,
                cx,
            ),
            Ask::PlaidRemoveKeys => {
                self.plaid_call(Method::DELETE, "/plaid/keys".into(), None, window, cx)
            }
        }
    }

    /// The question's words, in the web's (naming the accounts a removal leaves manual).
    fn ask_words(&self, ask: &Ask) -> (String, &'static str, bool) {
        match ask {
            Ask::Backfill(id) => {
                let c = self.connection(id).cloned().unwrap_or(Value::Null);
                let back = match s(&c["backfill_cursor"]) {
                    "" => "about 90 days ago".into(),
                    d => values::date(d),
                };
                (format!("Fetch older history? {OLDER_HELP} Fetched back to {back}."), "Fetch older history", false)
            }
            Ask::Remove(id) => {
                let mut fed: Vec<String> = list(self.data.get("accounts"))
                    .iter()
                    .filter(|a| s(&a["connection_id"]) == id && a["closed_at"].is_null())
                    .map(|a| s(&a["name"]).to_string())
                    .collect();
                fed.sort();
                let accounts = if fed.is_empty() {
                    "No Purser account takes its feed.".to_string()
                } else {
                    format!(
                        "These accounts keep every transaction and become manual until you map them to another connection: {}.",
                        fed.join(", ")
                    )
                };
                let plaid = self.connection(id).is_some_and(|c| c["provider"] == "plaid");
                let provider = if plaid {
                    "It stops syncing for good."
                } else {
                    "It stops syncing for good. Purser forgets the access; revoke it at SimpleFIN Bridge if you want it stopped there too."
                };
                (format!("Remove this connection? {provider} {accounts}"), "Remove connection", true)
            }
            Ask::PlaidLink => (
                "Starting a link can use one of your Plaid Items for good, even if you do not finish it. On a Trial plan, removing it later does not give the Item back.".into(),
                "Start the link",
                false,
            ),
            Ask::PlaidRemoveKeys => ("Remove the saved Plaid keys?".into(), "Remove keys", true),
        }
    }

    // ---- drawing ------------------------------------------------------------------------------

    fn state_of(&self, c: &Value) -> (String, Tone) {
        if c["status"] == "disabled" {
            return ("Removed".into(), Tone::Neutral);
        }
        let inv = self.inventory_of(c);
        let groups = self.groups(c);
        let problems =
            inventory::problems(&groups, inv["access_refused"].as_str(), &inv["stale_days"]);
        if let Some(p) = problems.first() {
            let tone = match p.tone {
                StateTone::Bad => Tone::Negative,
                StateTone::Warn => Tone::Warning,
                _ => Tone::Neutral,
            };
            return (p.text.clone(), tone);
        }
        if s(&c["last_fetch_at"]).is_empty() {
            ("Not synced yet".into(), Tone::Neutral)
        } else {
            ("Current".into(), Tone::Positive)
        }
    }

    fn connections_table(
        &self,
        provider: &str,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let rows = self.rows();
        let columns = vec![
            Column::fill("connection", "Connection"),
            Column::words("state", "State", rems(14.)),
            Column::words("synced", "Last synced", rems(12.)),
            Column::number("accounts", "Accounts", rems(5.5)),
        ];
        let mut out = vec![];
        let mut focused = None;
        for (ix, c) in rows
            .iter()
            .enumerate()
            .filter(|(_, c)| c["provider"] == provider)
        {
            let id = s(&c["id"]).to_string();
            let name = crate::accounts::provider_name(s(&c["provider"]));
            let groups = self.groups(c);
            let banks: Vec<String> = groups.iter().map(|g| g.name.clone()).collect();
            let accounts = groups
                .iter()
                .flat_map(|g| &g.rows)
                .filter(|r| {
                    r.inv.as_ref().is_some_and(|i| i["connected"] == true) && r.path().is_some()
                })
                .count();
            let (state, tone) = self.state_of(c);
            let synced = match s(&c["last_fetch_at"]) {
                "" => "Never".to_string(),
                ts => values::timestamp_ago(ts, chrono::Utc::now().timestamp()),
            };
            if ix == self.conn {
                focused = Some(out.len());
            }
            let live = c["status"] != "disabled";
            let syncing = self.syncing.contains(&id);
            let (sync_id, menu_id) = (id.clone(), id.clone());
            let end = div().flex().gap_1().when(live, |d| {
                d.child(
                    controls::command(
                        format!("sync-{ix}"),
                        if syncing { "Syncing…" } else { "Sync now" },
                        CommandId::SyncNow,
                        ButtonKind::Standard,
                    )
                    .accessibility_label(format!("Sync {name} now"))
                    .on_press(ui::pressed(cx, move |p: &mut Self, w, cx| {
                        p.sync(sync_id.clone(), w, cx)
                    })),
                )
                .child(settings::anchored(
                    &self.anchors,
                    format!("conn-{id}"),
                    controls::button(format!("conn-{ix}-more"), "⋯", ButtonKind::Quiet)
                        .accessibility_label(format!("More actions for {name}"))
                        .on_press(ui::pressed(cx, move |p: &mut Self, w, cx| {
                            p.conn = ix;
                            p.open_menu(MenuOf::Connection(menu_id.clone()), None, w, cx)
                        })),
                ))
            });
            out.push(
                Row::item(
                    format!("conn-{ix}"),
                    format!("{name}, {state}, last synced {synced}, {accounts} accounts"),
                )
                .cell(
                    div()
                        .flex()
                        .flex_col()
                        .min_w_0()
                        .child(
                            div()
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .child(name.clone()),
                        )
                        .when(!banks.is_empty(), |d| {
                            d.child(
                                div()
                                    .text_xs()
                                    .truncate()
                                    .text_color(crate::appearance::hsla(
                                        crate::appearance::tokens(cx).text_secondary,
                                    ))
                                    .child(banks.join(", ")),
                            )
                        }),
                )
                .cell(div().child(controls::state_pill(state, tone, cx)))
                .cell(div().text_sm().truncate().child(synced))
                .cell(accounts.to_string())
                .end(end)
                .on_press(Rc::new(ui::pressed(cx, move |p: &mut Self, w, cx| {
                    p.conn = ix;
                    w.focus(&p.focus, cx);
                    cx.notify();
                }))),
            );
        }
        Table::new(format!("connections-{provider}"), "Connections", columns)
            .rows(out)
            .focused(focused)
            .end_width(rems(8.5))
            .empty("No connection yet.")
            .render(window, cx)
            .into_any_element()
    }

    /// What needs the person about one connection, in words.
    fn problems(&self, c: &Value, cx: &App) -> Vec<AnyElement> {
        let id = s(&c["id"]);
        let inv = self.inventory_of(c);
        let groups = self.groups(c);
        let provider = crate::accounts::provider_name(s(&c["provider"]));
        let admin = self.admin(cx);
        let mut out = vec![];
        if c["status"] == "disabled" {
            out.push(Notice::info(format!("removed-{id}"), "This connection no longer syncs. Its accounts keep their history and are manual until you map them to another connection.").into_any_element());
            return out;
        }
        if let Some(r) = inv["access_refused"].as_str().filter(|r| !r.is_empty()) {
            out.push(Notice::error(format!("refused-{id}"), r.to_string()).into_any_element());
        }
        for g in groups
            .iter()
            .filter(|g| g.needs_login() || g.issue.is_some())
        {
            let name = match &g.label {
                Some(l) => format!("{} · {l}", g.name),
                None => g.name.clone(),
            };
            let words = if g.action.as_deref() == Some("repair") {
                format!(
                    "Plaid needs you to sign in to {} again; its accounts stop updating until you repair the link.{}",
                    g.name,
                    if admin {
                        ""
                    } else {
                        " An administrator can repair it here."
                    }
                )
            } else {
                format!("{name}: {}", g.words())
            };
            let n = if g.needs_login() {
                Notice::error(format!("bank-{id}-{}", g.key), words)
            } else {
                Notice::warning(format!("bank-{id}-{}", g.key), words)
            };
            out.push(n.into_any_element());
        }
        let messages = inventory::other_messages(c, &groups);
        if !messages.is_empty() {
            out.push(
                Notice::warning(
                    format!("messages-{id}"),
                    format!(
                        "{provider} reported with the latest sync: {}",
                        messages.join("; ")
                    ),
                )
                .into_any_element(),
            );
        }
        // A device without the role is told so once, above the lists (the settings' read).
        if let Some(Err(e)) = self.discovered.get(id)
            && !notice::must_sign_in_again(e)
        {
            out.push(
                Notice::failed(
                    format!("discovered-{id}"),
                    "Could not load the bank balances and mappings.",
                    e,
                )
                .into_any_element(),
            );
        }
        for (p, ok, words) in &self.results {
            if *p == Place::Connection(id.to_string()) {
                out.push(if *ok {
                    Notice::success(format!("result-{id}-{}", out.len()), words.clone())
                        .into_any_element()
                } else {
                    Notice::error(format!("result-{id}-{}", out.len()), words.clone())
                        .into_any_element()
                });
            }
        }
        out
    }

    /// One connection's banks and accounts, grouped by bank.
    fn accounts_table(
        &self,
        c: &Value,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let id = s(&c["id"]).to_string();
        let groups = self.groups(c);
        if groups.is_empty() || c["status"] == "disabled" {
            return None;
        }
        let t = crate::appearance::tokens(cx);
        let secondary = crate::appearance::hsla(t.text_secondary);
        let admin = self.admin(cx) && self.discovered.get(&id).is_some_and(|r| r.is_ok());
        let names = values::Names::new(
            list(self.data.get("accounts"))
                .iter()
                .map(|a| (s(&a["path"]).to_string(), s(&a["name"]).to_string())),
        );
        let mut columns = vec![
            Column::fill("bank-account", "Bank account"),
            Column::words("purser-account", "Purser account", rems(14.)),
            Column::new(
                "balance",
                "Bank balance",
                Width::Fixed(rems(10.)),
                Align::End,
            ),
        ];
        if admin {
            columns.push(Column::new(
                "compared",
                "Compared with Purser",
                Width::Fixed(rems(9.)),
                Align::End,
            ));
        }
        let all: Vec<&Value> = groups
            .iter()
            .flat_map(|g| &g.rows)
            .filter_map(|r| r.disc.as_ref())
            .collect();
        let mut rows = vec![];
        let mut item = 0usize;
        let mut focused = None;
        for g in &groups {
            let pill = if g.needs_login() {
                controls::state_pill("Needs login", Tone::Negative, cx)
            } else if g.issue.is_some() {
                controls::state_pill("Error", Tone::Warning, cx)
            } else {
                controls::state_pill("OK", Tone::Positive, cx)
            };
            let name = match &g.label {
                Some(l) => format!("{} · {l}", g.name),
                None => g.name.clone(),
            };
            let mut heading =
                Row::group(format!("bank-{}", g.key), format!("{name}, {}", g.words())).cell(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(div().truncate().child(name.clone()))
                        .child(pill),
                );
            if g.other_accounts > 0 {
                heading = heading.cell(div().text_xs().font_weight(gpui::FontWeight::NORMAL).text_color(secondary).child(format!(
                    "{} at this link {} not read: this version reads only investment accounts.",
                    values::plural(g.other_accounts as i64, "bank or card account", "bank or card accounts"),
                    if g.other_accounts == 1 { "is" } else { "are" }
                )));
            }
            rows.push(heading);
            for r in &g.rows {
                let d = r.disc.as_ref();
                let inv = r.inv.as_ref();
                let name = r.name();
                let mask = d.map(|d| s(&d["mask"])).filter(|m| !m.is_empty());
                let twin = d.and_then(|d| {
                    if !d["mapped_account_id"].is_null()
                        || d["ignored"] == true
                        || s(&d["name"]).is_empty()
                    {
                        return None;
                    }
                    all.iter()
                        .find(|o| {
                            !s(&o["mapped_account_path"]).is_empty()
                                && o["name"] == d["name"]
                                && o["mask"] == d["mask"]
                                && o["currency"] == d["currency"]
                        })
                        .map(|o| names.name(s(&o["mapped_account_path"])))
                });
                let ambiguous = inv.is_some_and(|i| i["ambiguous"] == true)
                    || d.is_some_and(|d| d["ambiguous"] == true);
                let purser: AnyElement = match r.path() {
                    Some(path) => div()
                        .truncate()
                        .child(format!(
                            "{}{}",
                            names.name(path),
                            if inv.is_some_and(|i| i["closed"] == true) {
                                " (closed)"
                            } else {
                                ""
                            }
                        ))
                        .into_any_element(),
                    None if r.ignored() => {
                        controls::state_pill("Ignored", Tone::Neutral, cx).into_any_element()
                    }
                    None => {
                        let proposal = d.map(map::start);
                        div()
                            .flex()
                            .flex_col()
                            .gap_0p5()
                            .child(div().child(controls::state_pill(
                                "Not in Purser yet",
                                Tone::Warning,
                                cx,
                            )))
                            .children(proposal.filter(|_| admin).map(|p| {
                                div()
                                    .text_xs()
                                    .text_color(secondary)
                                    .truncate()
                                    .child(format!(
                                        "Add as {} · {}",
                                        p.name,
                                        crate::accounts::type_words(&p.kind)
                                    ))
                            }))
                            .into_any_element()
                    }
                };
                let currency = d
                    .map(|d| s(&d["currency"]))
                    .filter(|c| !c.is_empty())
                    .unwrap_or("USD");
                let balance_date = inv
                    .map(|i| s(&i["balance_date"]))
                    .filter(|d| !d.is_empty())
                    .or(d.map(|d| s(&d["balance_date"])).filter(|d| !d.is_empty()));
                let as_of = match balance_date {
                    Some(day) => format!(
                        "as of {}{}",
                        values::date(day),
                        inv.and_then(|i| i["days_since_balance"].as_i64())
                            .filter(|n| *n > 0)
                            .map(|n| format!(" ({n}d ago)"))
                            .unwrap_or_default()
                    ),
                    None => "no date from the bank".into(),
                };
                let balance = div()
                    .flex()
                    .flex_col()
                    .items_end()
                    .when_some(d.filter(|_| admin), |el, d| {
                        el.child(values::money(d["balance"].as_str(), currency))
                    })
                    .child(div().text_xs().text_color(secondary).child(as_of))
                    .when(r.stale(), |el| {
                        el.child(controls::state_pill("Stale", Tone::Warning, cx))
                    })
                    .when_some(inv.and_then(|i| i["issue"]["message"].as_str()), |el, m| {
                        el.child(
                            div()
                                .text_xs()
                                .text_color(crate::appearance::hsla(t.warning))
                                .child(m.to_string()),
                        )
                    });
                let compared: AnyElement = match d {
                    Some(d) if !d["drift"].is_null() => controls::state_pill(
                        format!("{} off", values::money(d["drift"].as_str(), currency)),
                        Tone::Warning,
                        cx,
                    )
                    .into_any_element(),
                    Some(d) if !d["ledger_balance"].is_null() => {
                        controls::state_pill("Matches", Tone::Positive, cx).into_any_element()
                    }
                    _ => div()
                        .text_color(secondary)
                        .child(values::MISSING)
                        .into_any_element(),
                };
                let ext = d.map(|d| s(&d["external_id"]).to_string());
                let has_menu = admin
                    && ext
                        .as_ref()
                        .is_some_and(|e| !self.account_menu(&id, e, cx).is_empty());
                let ix = item;
                if ix == self.account {
                    focused = Some(rows.len());
                }
                let mut row = Row::item(format!("acct-{}-{ix}", g.key), format!("{name}, {}", match r.path() {
                    Some(p) => names.name(p),
                    None if r.ignored() => "ignored".into(),
                    None => "not in Purser yet".into(),
                }))
                .depth(1)
                .cell(
                    div()
                        .flex()
                        .flex_col()
                        .min_w_0()
                        .child(div().truncate().child(match mask {
                            Some(m) => format!("{name} · ending {m}"),
                            None => name.clone(),
                        }))
                        .children(twin.map(|tw| div().text_xs().text_color(secondary).child(format!(
                            "Looks like a duplicate of {tw}, delivered through another bank login. Ignore it unless it is a different account."
                        ))))
                        .when(ambiguous, |el| el.child(div().text_xs().text_color(crate::appearance::hsla(t.warning)).child("Two bank logins send this account id, so it is not imported."))),
                )
                .cell(purser)
                .cell(balance);
                if admin {
                    row = row.cell(compared);
                }
                if let Some(ext) = ext.filter(|_| has_menu) {
                    let (conn_a, ext_a) = (id.clone(), ext.clone());
                    let (conn_b, ext_b) = (id.clone(), ext.clone());
                    let waiting = r.waiting();
                    row = row.end(
                        div()
                            .flex()
                            .gap_1()
                            .when(waiting, |el| {
                                el.child(
                                    controls::button(
                                        format!("add-{ix}"),
                                        "Add",
                                        ButtonKind::Standard,
                                    )
                                    .accessibility_label(format!("Add {name}"))
                                    .on_press(ui::pressed(
                                        cx,
                                        move |p: &mut Self, w, cx| {
                                            if let Some(row) =
                                                p.discovered_row(&conn_a, &ext_a).cloned()
                                            {
                                                let v = Self::start_values(&row);
                                                p.map_account(conn_a.clone(), row, v, w, cx);
                                            }
                                        },
                                    )),
                                )
                            })
                            .child(settings::anchored(
                                &self.anchors,
                                format!("acct-{id}-{ext}"),
                                controls::button(format!("acct-{ix}-more"), "⋯", ButtonKind::Quiet)
                                    .accessibility_label(format!("More actions for {name}"))
                                    .on_press(ui::pressed(cx, move |p: &mut Self, w, cx| {
                                        p.account = ix;
                                        p.open_menu(
                                            MenuOf::Account(conn_b.clone(), ext_b.clone()),
                                            None,
                                            w,
                                            cx,
                                        )
                                    })),
                            )),
                    );
                }
                row = row.on_press(Rc::new(ui::pressed(cx, move |p: &mut Self, w, cx| {
                    p.account = ix;
                    w.focus(&p.accounts_focus, cx);
                    cx.notify();
                })));
                rows.push(row);
                item += 1;
            }
        }
        let count = item;
        let conn_id = id.clone();
        let table = Table::new(format!("accounts-{id}"), "Banks and accounts", columns)
            .rows(rows)
            .focused(if self.accounts_focus.contains_focused(window, cx) {
                focused
            } else {
                None
            })
            .track_focus(&self.accounts_focus)
            .end_width(rems(if admin { 6.5 } else { 0. }))
            .render(window, cx)
            .on_action(cx.listener(move |p, _: &SelectNext, _, cx| {
                p.account = (p.account + 1).min(count.saturating_sub(1));
                cx.notify();
            }))
            .on_action(cx.listener(|p, _: &SelectPrev, _, cx| {
                p.account = p.account.saturating_sub(1);
                cx.notify();
            }))
            .on_action(cx.listener(|p, _: &SelectFirst, _, cx| {
                p.account = 0;
                cx.notify();
            }))
            .on_action(cx.listener(move |p, _: &SelectLast, _, cx| {
                p.account = count.saturating_sub(1);
                cx.notify();
            }))
            .on_action(cx.listener({
                let conn = conn_id.clone();
                move |p, _: &OpenItem, w, cx| p.open_account_menu(&conn, None, w, cx)
            }))
            .on_action(cx.listener({
                let conn = conn_id.clone();
                move |p, _: &OpenMenu, w, cx| p.open_account_menu(&conn, None, w, cx)
            }))
            .on_mouse_down(
                gpui::MouseButton::Right,
                cx.listener(move |p, e: &gpui::MouseDownEvent, w, cx| {
                    p.open_account_menu(&conn_id, Some(At::Pointer(e.position)), w, cx);
                    cx.stop_propagation();
                }),
            );
        let waiting = groups
            .iter()
            .flat_map(|g| &g.rows)
            .filter(|r| r.waiting())
            .count();
        Some(
            div()
                .flex()
                .flex_col()
                .gap_2()
                .when(admin && waiting > 0, |el| {
                    el.child(Notice::warning(
                        format!("waiting-{id}"),
                        format!(
                            "{} not in Purser yet (listed first under {} bank). Add starts it as Purser proposes; Map… links it to a new or existing Purser account and imports its already-fetched transactions. Ignore is for a duplicate, or an account that does not belong in this ledger; it can be tracked again later.",
                            if waiting == 1 { "One bank account is".to_string() } else { format!("{waiting} bank accounts are") },
                            if waiting == 1 { "its" } else { "their" }
                        ),
                    ))
                })
                .child(table)
                .when(admin, |el| el.child(div().text_xs().text_color(secondary).child(COMPARED_NOTE)))
                .into_any_element(),
        )
    }

    fn open_account_menu(
        &mut self,
        conn: &str,
        at: Option<At>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(c) = self.connection(conn).cloned() else {
            return;
        };
        let groups = self.groups(&c);
        let Some(r) = groups.iter().flat_map(|g| &g.rows).nth(self.account) else {
            return;
        };
        let Some(ext) = r.disc.as_ref().map(|d| s(&d["external_id"]).to_string()) else {
            return;
        };
        self.open_menu(MenuOf::Account(conn.to_string(), ext), at, window, cx);
    }

    fn schedule_line(&self, cx: &mut Context<Self>, window: &Window) -> Option<AnyElement> {
        if !self.admin(cx) {
            return None;
        }
        let config = self.data.get("config");
        let v = &config["values"];
        let loaded = !v.is_null();
        let zone = s(&v["timezone"]);
        let words = if loaded {
            let mut w = inventory::schedule_words(&v["sync_schedule"]);
            if let Some(first) = w.get_mut(0..1) {
                first.make_ascii_uppercase();
            }
            if v["sync_schedule"]["preset"] == "daily"
                || s(&v["sync_schedule"]["preset"]).is_empty()
            {
                w.push_str(&format!(", household time ({zone})"));
            }
            if let Some(d) = v["feed_stale_days"].as_u64() {
                w.push_str(&format!(
                    " · Stale after {}",
                    values::plural(d as i64, "day", "days")
                ));
            }
            w
        } else {
            settings::not_loaded().into()
        };
        let mut help = SCHEDULE_HELP.to_string();
        if config["sync_reschedule_live"] == false {
            help.push(' ');
            help.push_str(WORKER_NOTE);
        }
        Some(
            settings::lines(
                "schedule-lines",
                "Sync schedule",
                vec![Line {
                    id: "schedule",
                    title: "Sync schedule".into(),
                    help: Some(help.into()),
                    value: div().child(words).into_any_element(),
                    notice: self.said(&Place::Schedule),
                    editable: loaded,
                }],
                None,
                &self.sheet_focus,
                settings::with_ix(cx, |p: &mut Self, _, w, cx| p.open(Edit::Schedule, w, cx)),
                settings::with_ix(cx, |_: &mut Self, _, _, _| {}),
                window,
                cx,
            )
            .into_any_element(),
        )
    }

    fn plaid_block(&self, cx: &mut Context<Self>, window: &Window) -> AnyElement {
        let t = crate::appearance::tokens(cx);
        let secondary = crate::appearance::hsla(t.text_secondary);
        let config = self.data.get("config");
        let on = plaid_enabled(config);
        let heading = div()
            .flex()
            .items_center()
            .gap_2()
            .child(ui::heading("plaid", 2, "Plaid").font_weight(gpui::FontWeight::SEMIBOLD))
            .when(!on, |d| {
                d.child(controls::state_pill("Coming soon", Tone::Neutral, cx))
            });
        let mut block = div().flex().flex_col().gap_2().child(heading).child(
            div()
                .text_sm()
                .text_color(secondary)
                .child(if on { PLAID_WORDS } else { PLAID_SOON }),
        );
        if !on || !self.admin(cx) {
            return block.into_any_element();
        }
        let status = self.data.get("plaid");
        let keys = if status["configured"] == true {
            format!(
                "Plaid keys for {} are saved. Purser never shows them again.",
                values::humanize(s(&status["environment"]))
            )
        } else if status["client_id_set"] == true || status["secret_set"] == true {
            format!(
                "{} is saved, but not both.",
                if status["client_id_set"] == true {
                    "A client ID"
                } else {
                    "A secret"
                }
            )
        } else {
            "No Plaid keys saved.".into()
        };
        let linked = status["counts"]["linked"].as_i64().unwrap_or(0);
        block = block.child(
            settings::lines(
                "plaid-lines",
                "Plaid keys",
                vec![Line {
                    id: "plaid-keys",
                    title: "Keys and links".into(),
                    help: Some(format!(
                        "Purser has linked {linked} Plaid {} in {} (an estimate: every link you start can use one of a Trial plan's 10 Items for good, and removing one does not give it back). The Plaid Dashboard has the real count.",
                        if linked == 1 { "Item" } else { "Items" },
                        values::humanize(s(&status["environment"]))
                    ).into()),
                    value: div().child(keys).into_any_element(),
                    notice: self.said(&Place::Plaid),
                    editable: true,
                }],
                None,
                &self.sheet_focus,
                settings::with_ix(cx, |p: &mut Self, _, w, cx| p.open(Edit::PlaidKeys, w, cx)),
                settings::with_ix(cx, |_: &mut Self, _, _, _| {}),
                window,
                cx,
            ),
        );
        let mut actions = div().flex().flex_wrap().gap_2();
        if status["configured"] == true {
            actions = actions
                .child(
                    controls::button(
                        "plaid-link",
                        "Link a brokerage through Plaid…",
                        ButtonKind::Standard,
                    )
                    .on_press(ui::pressed(cx, |p: &mut Self, w, cx| {
                        p.ask(Ask::PlaidLink, w, cx)
                    })),
                )
                .child(
                    controls::button("plaid-test", "Test these keys", ButtonKind::Standard)
                        .on_press(ui::pressed(cx, |p: &mut Self, w, cx| {
                            p.plaid_call(Method::POST, "/plaid/keys/test".into(), None, w, cx)
                        })),
                );
        }
        if (status["client_id_set"] == true || status["secret_set"] == true)
            && list(&status["items"]).is_empty()
        {
            actions = actions.child(
                controls::button("plaid-remove", "Remove keys…", ButtonKind::Destructive).on_press(
                    ui::pressed(cx, |p: &mut Self, w, cx| p.ask(Ask::PlaidRemoveKeys, w, cx)),
                ),
            );
        }
        block = block.child(actions);
        let sessions: Vec<Value> = self
            .link
            .iter()
            .cloned()
            .chain(
                list(&status["sessions"])
                    .iter()
                    .filter(|s| s["state"] == "waiting")
                    .cloned(),
            )
            .collect();
        if let Some(session) = sessions.first() {
            let url = s(&session["url"]).to_string();
            let id = s(&session["id"]).to_string();
            let waiting = session["state"] == "waiting";
            let mut n = if waiting {
                Notice::info("plaid-link-state", plaid_link_words(session))
            } else {
                Notice::success("plaid-link-state", plaid_link_words(session))
            };
            if waiting && hosted_link(&url) {
                let this = cx.entity().downgrade();
                n = n.action("Open Plaid", move |_, cx| {
                    let url = url.clone();
                    this.update(cx, |p, cx| p.open_link(url, cx)).ok();
                });
            }
            block = block.child(n);
            if waiting {
                block = block.child(
                    controls::button("plaid-check", "Check the link", ButtonKind::Standard)
                        .on_press(ui::pressed(cx, move |p: &mut Self, w, cx| {
                            p.plaid_call(
                                Method::POST,
                                format!("/plaid/links/{id}/poll"),
                                None,
                                w,
                                cx,
                            )
                        })),
                );
            }
        }
        block.into_any_element()
    }

    fn sheet(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let form = self.form.as_ref()?;
        let input = |i: usize, id: &str, label: &str| {
            kit::field::tag(
                id.to_string(),
                Input::new(&form.inputs[i]).aria_label(label.to_string()),
            )
            .w_full()
        };
        let choice = |i: usize, id: &str, label: &str| {
            kit::field::tag(
                id.to_string(),
                form.choices[i].element(id.to_string(), label, false),
            )
        };
        let help = |words: &str| general::help_text(words, cx);
        let mut close_only = false;
        let (sheet, save) = match &form.edit {
            Edit::Add => (
                Sheet::new("connections-sheet", "Add a SimpleFIN connection")
                    .context("Connections")
                    .child(help(ADD_HELP))
                    .child(
                        Field::new("token-field", "Setup token")
                            .help("It works once. Purser never shows it again.")
                            .child(input(0, "setup-token", "Setup token")),
                    ),
                "Connect",
            ),
            Edit::Schedule => {
                let daily = form.choices[0].value(cx).as_deref() == Some("daily");
                let zone = s(&self.data.get("config")["values"]["timezone"]).to_string();
                let utc = matches!(zone.as_str(), "UTC" | "Etc/UTC");
                let mut sheet = Sheet::new("connections-sheet", "Sync schedule")
                    .context("Connections")
                    .child(help(SCHEDULE_HELP))
                    .child(Field::new("preset-field", "Frequency").child(choice(
                        0,
                        "sync-preset",
                        "Frequency",
                    )));
                if daily {
                    sheet = sheet.child(
                        Field::new("time-field", format!("Time ({zone})"))
                            .help(format!("A time on the clock in the household time zone ({zone}), such as 6:30 AM."))
                            .child(input(0, "sync-time", "Time")),
                    );
                    if !utc {
                        sheet = sheet.child(help(DST_NOTE));
                    }
                }
                sheet = sheet.child(
                    Field::new("stale-field", "Stale after (days)")
                        .help("From 1 to 90 days.")
                        .child(input(1, "feed-stale-days", "Stale after (days)")),
                );
                if self.data.get("config")["sync_reschedule_live"] == false {
                    sheet = sheet.child(help(WORKER_NOTE));
                }
                (sheet, "Save")
            }
            Edit::Refetch(conn) => {
                let mapped: Vec<(String, String)> = {
                    let c = self.connection(conn).cloned().unwrap_or(Value::Null);
                    let inv = self.inventory_of(&c);
                    let names = values::Names::new(
                        list(self.data.get("accounts"))
                            .iter()
                            .map(|a| (s(&a["path"]).to_string(), s(&a["name"]).to_string())),
                    );
                    list(&inv["logins"])
                        .iter()
                        .flat_map(|l| list(&l["accounts"]))
                        .filter(|a| a["connected"] == true && !s(&a["account"]).is_empty())
                        .map(|a| (s(&a["account"]).to_string(), names.name(s(&a["account"]))))
                        .collect()
                };
                let mut chips = div().flex().flex_wrap().gap_2();
                for (i, (path, name)) in mapped.into_iter().enumerate() {
                    let on = form.chosen.contains(&path);
                    chips = chips.child(
                        controls::toggle_chip(format!("refetch-acct-{i}"), name, on).on_press(
                            ui::pressed(cx, move |p: &mut Self, _, cx| {
                                if let Some(f) = &mut p.form
                                    && !f.chosen.remove(&path)
                                {
                                    f.chosen.insert(path.clone());
                                }
                                cx.notify();
                            }),
                        ),
                    );
                }
                (
                    Sheet::new("connections-sheet", "Re-fetch a date range")
                        .context("Connections")
                        .child(help(REFETCH_HELP))
                        .child(Field::new("refetch-from", "From").child(form.dates[0].clone()))
                        .child(Field::new("refetch-to", "To").child(form.dates[1].clone()))
                        .child(
                            Field::new("refetch-accounts", "Accounts")
                                .help("None chosen: all of them.")
                                .child(chips),
                        ),
                    "Re-fetch",
                )
            }
            Edit::Comparison(conn) => {
                close_only = true;
                let mut sheet = Sheet::new("connections-sheet", "How balances are compared")
                    .context("Connections")
                    .child(help(COMPARISON_HELP));
                for (i, d) in self.comparison_rows(conn).iter().enumerate() {
                    let currency = s(&d["currency"]);
                    let name = match s(&d["mapped_account_name"]) {
                        "" => values::path_leaf(s(&d["mapped_account_path"])),
                        n => n.to_string(),
                    };
                    let basis = BASES.iter().find(|(k, ..)| *k == s(&d["drift_basis"]));
                    let diff = match d["drift"].as_str() {
                        Some(x) => format!(
                            "Difference {}{}{}",
                            values::money(Some(x), currency),
                            basis.map(|(_, l, _)| format!(" ({l})")).unwrap_or_default(),
                            if d["drift_basis_pinned"] == true {
                                ", pinned"
                            } else {
                                ""
                            }
                        ),
                        None => "No difference".into(),
                    };
                    sheet = sheet.child(
                        Field::new(format!("basis-{i}"), name.clone())
                            .help(format!(
                                "Bank {} · Purser {} · {diff}{}",
                                values::money(d["balance"].as_str(), currency),
                                values::money(d["ledger_balance"].as_str(), currency),
                                basis.map(|(_, _, h)| format!(". {h}")).unwrap_or_default()
                            ))
                            .child(choice(
                                i,
                                &format!("basis-choice-{i}"),
                                &format!("Drift basis for {name}"),
                            )),
                    );
                }
                (sheet, "Close")
            }
            Edit::Map(conn, external) => {
                let row = self
                    .discovered_row(conn, external)
                    .cloned()
                    .unwrap_or(Value::Null);
                let create = form.choices[0].value(cx).as_deref() == Some("create");
                let mut sheet = Sheet::new("connections-sheet", "Map a bank account")
                    .context(map::bank_name(&row).to_string())
                    .child(
                        Field::new("map-target", "Map to")
                            .help("A new Purser account, or one you have.")
                            .child(choice(0, "map-target-choice", "Map to")),
                    );
                if create {
                    sheet = sheet
                        .child(Field::new("map-name", "Account name").child(input(0, "map-name-input", "Account name")))
                        .child(Field::new("map-type", "Account type").child(choice(1, "map-type-choice", "Account type")))
                        .child(Field::new("map-path", "Ledger path").help("Where the account sits in the ledger, such as assets.checking.").child(input(1, "map-path-input", "Ledger path")));
                } else {
                    sheet = sheet.child(
                        Field::new("map-start", "Import transactions from").optional()
                            .help("Left empty, Purser imports from the day it proposes for that account.")
                            .child(form.dates[0].clone()),
                    );
                }
                let flag = form.flag;
                sheet = sheet.child(
                    controls::toggle_chip("map-starting", "Start from the bank's balance", flag)
                        .on_press(ui::pressed(cx, |p: &mut Self, _, cx| {
                            if let Some(f) = &mut p.form {
                                f.flag = !f.flag;
                            }
                            cx.notify();
                        })),
                );
                for note in map::notes(&row) {
                    sheet = sheet.child(help(&note));
                }
                (sheet, "Map account")
            }
            Edit::PlaidKeys => (
                Sheet::new("connections-sheet", "Plaid keys")
                    .context("Connections")
                    .child(help(
                        "Enter both to replace the saved keys. Purser never shows them again.",
                    ))
                    .child(Field::new("plaid-env", "Environment").child(choice(
                        0,
                        "plaid-env-choice",
                        "Environment",
                    )))
                    .child(Field::new("plaid-client", "Client ID").child(input(
                        0,
                        "plaid-client-id",
                        "Client ID",
                    )))
                    .child(Field::new("plaid-secret", "Secret").child(input(
                        1,
                        "plaid-secret-input",
                        "Secret",
                    ))),
                "Save",
            ),
        };
        let fields: Vec<FocusHandle> = form
            .inputs
            .iter()
            .map(|i| i.read(cx).focus_handle(cx))
            .collect();
        let mut sheet = sheet
            .focus(&self.sheet_focus)
            .next_on_enter(fields)
            .error(form.error.clone())
            .on_save(ui::pressed(cx, |p: &mut Self, w, cx| p.save(w, cx)))
            .on_cancel(ui::pressed(cx, |p: &mut Self, w, cx| p.close(w, cx)))
            .over_page();
        sheet = if close_only {
            sheet.cancel_label("Close")
        } else {
            sheet.save(save, true, form.busy)
        };
        Some(sheet.render(cx).into_any_element())
    }
}

/// The basis choice of one compared account: Auto (with what was learned) or a pin.
fn basis_options(row: &Value) -> Vec<Opt> {
    let learned = row["drift_basis_learned"]
        .as_str()
        .or(row["drift_basis"].as_str());
    let learned = BASES
        .iter()
        .find(|(k, ..)| Some(*k) == learned)
        .map(|(_, l, _)| format!(" (learned: {l})"))
        .unwrap_or_default();
    vec![
        Opt::new("auto", format!("Auto{learned}")),
        Opt::new("pending_inclusive", "Pin incl. pending"),
        Opt::new("posted_only", "Pin posted only"),
    ]
}

impl Focusable for ConnectionsPage {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Page for ConnectionsPage {
    fn route(&self) -> Route {
        Route::Settings {
            section: "connections".into(),
        }
    }
    fn draws_header(&self) -> bool {
        true
    }
    fn commands(&self) -> &'static [CommandId] {
        &[CommandId::SyncNow, CommandId::AddItem]
    }
    fn add_label(&self) -> Option<&'static str> {
        Some("Add a connection…")
    }
    fn run_command(&mut self, id: CommandId, window: &mut Window, cx: &mut Context<Self>) -> bool {
        match id {
            CommandId::SyncNow => {
                if let Some(c) = self.focused_id() {
                    self.sync(c, window, cx);
                }
                true
            }
            CommandId::AddItem if self.admin(cx) => {
                self.open(Edit::Add, window, cx);
                true
            }
            _ => false,
        }
    }
    fn hints(&self) -> &'static [CommandId] {
        &[
            CommandId::SelectNext,
            CommandId::OpenMenu,
            CommandId::SyncNow,
        ]
    }
    fn save_view(&self, _: &Window, _: &App) -> Option<ViewState> {
        Some(ViewState::new(View(self.conn, self.account)))
    }
    fn restore_view(&mut self, view: ViewState, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(View(conn, account)) = view.take() {
            self.conn = conn;
            self.account = account;
            cx.notify();
        }
    }
    fn anchor(&self, _: &Window, _: &App) -> Option<Anchor> {
        Some(Anchor::page(&self.route()))
    }
}

impl Render for ConnectionsPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let admin = self.admin(cx);
        let t = crate::appearance::tokens(cx);
        let secondary = crate::appearance::hsla(t.text_secondary);
        let mut header = settings::header("connections", window);
        if admin {
            header = header.action(
                controls::command(
                    "add-connection",
                    "Add a connection…",
                    CommandId::AddItem,
                    ButtonKind::Main,
                )
                .on_press(ui::pressed(cx, |p: &mut Self, w, cx| {
                    p.open(Edit::Add, w, cx)
                })),
            );
        }
        let mut body = kit::layout::reading().max_w(rems(60.));
        if let Some(unmapped) = &self.removed {
            let words = if unmapped.is_empty() {
                "No Purser account took its feed.".to_string()
            } else {
                format!(
                    "These accounts keep their history and are manual until you map them again: {}.",
                    unmapped.join(", ")
                )
            };
            body = body.child(
                Notice::success("connection-removed", format!("Connection removed. {words} To stop the access at SimpleFIN Bridge too, revoke it there."))
                    .dismissible(ui::pressed(cx, |p: &mut Self, _, cx| {
                        p.removed = None;
                        cx.notify();
                    })),
            );
        }
        body = body.children(self.said(&Place::Page));
        for (key, what) in [
            ("connections", "bank connections"),
            ("inventory", "the banks and accounts"),
            ("config", "the sync schedule and Plaid settings"),
        ] {
            if let Some(e) = self.data.error(key) {
                body = body.child(Notice::failed(
                    format!("load-{key}"),
                    format!("Could not load {what}."),
                    e,
                ));
            }
        }
        let loaded = self.data.answered("connections");
        let rows: Vec<Value> = self.rows().into_iter().cloned().collect();
        let simplefin: Vec<&Value> = rows
            .iter()
            .filter(|c| c["provider"] == "simplefin")
            .collect();
        body = body
            .child(ui::heading("simplefin", 2, "SimpleFIN").font_weight(gpui::FontWeight::SEMIBOLD))
            .child(div().text_sm().text_color(secondary).child(SIMPLEFIN_WORDS));
        if loaded {
            if simplefin.is_empty() {
                body = body.child(div().text_sm().child(if admin {
                    "No SimpleFIN connection yet."
                } else {
                    "No SimpleFIN connection yet. An administrator adds one here."
                }));
            } else {
                body = body.child(self.connections_table("simplefin", window, cx));
            }
        }
        for c in &simplefin {
            body = body.children(self.problems(c, cx));
            if let Some(t) = self.accounts_table(c, window, cx) {
                body = body.child(t);
            }
        }
        body = body.children(self.schedule_line(cx, window));
        let plaid: Vec<&Value> = rows.iter().filter(|c| c["provider"] == "plaid").collect();
        body = body.child(self.plaid_block(cx, window));
        if !plaid.is_empty() {
            body = body.child(self.connections_table("plaid", window, cx));
            for c in &plaid {
                body = body.children(self.problems(c, cx));
                if let Some(t) = self.accounts_table(c, window, cx) {
                    body = body.child(t);
                }
            }
        }
        let n = rows.len();
        let menu = self.menu.as_ref().map(|(_, m)| {
            m.render(
                window,
                cx,
                |p: &mut Self, item, w, cx| p.choose(item, w, cx),
                |p, w, cx| p.close_menu(w, cx),
                |p| p.menu.as_mut().map(|(_, m)| m),
            )
        });
        let confirm = self.ask.as_ref().map(|ask| {
            let (words, action, destructive) = self.ask_words(ask);
            Confirm::new("connections-confirm", words)
                .action(action, destructive)
                .cancel_focus(&self.confirm_focus)
                .on_answer(cx, |p: &mut Self, yes, w, cx| p.answer(yes, w, cx))
                .render(cx)
        });
        div()
            .id("connections")
            .relative()
            .size_full()
            .key_context(crate::commands::LIST)
            .track_focus(&self.focus)
            .on_action(cx.listener(move |p, _: &SelectNext, _, cx| {
                p.conn = (p.conn + 1).min(n.saturating_sub(1));
                cx.notify();
            }))
            .on_action(cx.listener(|p, _: &SelectPrev, _, cx| {
                p.conn = p.conn.saturating_sub(1);
                cx.notify();
            }))
            .on_action(cx.listener(|p, _: &SelectFirst, _, cx| {
                p.conn = 0;
                cx.notify();
            }))
            .on_action(cx.listener(move |p, _: &SelectLast, _, cx| {
                p.conn = n.saturating_sub(1);
                cx.notify();
            }))
            .on_action(cx.listener(|p, _: &OpenItem, w, cx| {
                if let Some(id) = p.focused_id() {
                    p.open_menu(MenuOf::Connection(id), None, w, cx)
                }
            }))
            .on_action(cx.listener(|p, _: &OpenMenu, w, cx| {
                if let Some(id) = p.focused_id() {
                    p.open_menu(MenuOf::Connection(id), None, w, cx)
                }
            }))
            .on_action(cx.listener(|p, _: &EditItem, w, cx| {
                if p.admin(cx) {
                    p.open(Edit::Schedule, w, cx)
                }
            }))
            .on_action(cx.listener(|p, _: &crate::commands::SyncNow, w, cx| {
                if let Some(id) = p.focused_id() {
                    p.sync(id, w, cx)
                }
            }))
            .on_action(cx.listener(|p, _: &crate::commands::AddItem, w, cx| {
                if p.admin(cx) {
                    p.open(Edit::Add, w, cx)
                }
            }))
            .child(
                kit::layout::page("connections-page")
                    .child(header)
                    .child(kit::layout::scroll("connections-scroll").child(body)),
            )
            .children(self.sheet(cx))
            .children(menu)
            .children(confirm)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plaid_is_read_only_when_the_server_has_it_on() {
        assert!(!plaid_enabled(
            &json!({"values": {}, "plaid_enabled": false})
        ));
        assert!(!plaid_enabled(&json!({"values": {}})));
        assert!(plaid_enabled(&json!({"values": {}, "plaid_enabled": true})));
    }

    #[test]
    fn hosted_link_must_belong_to_plaid() {
        assert!(hosted_link("https://secure.plaid.com/hl/example"));
        assert!(!hosted_link("http://secure.plaid.com/"));
        assert!(!hosted_link("https://secure.plaid.com.example.com/"));
        assert!(!hosted_link("https://secure.plaid.com@example.com/"));
    }

    #[test]
    fn clock_times_as_people_type_them() {
        assert_eq!(parse_clock("6:30"), Some((6, 30)));
        assert_eq!(parse_clock("06:30"), Some((6, 30)));
        assert_eq!(parse_clock("6:30 PM"), Some((18, 30)));
        assert_eq!(parse_clock("12:05 am"), Some((0, 5)));
        assert_eq!(parse_clock("18:30"), Some((18, 30)));
        assert_eq!(parse_clock("7"), Some((7, 0)));
        assert_eq!(parse_clock("25:00"), None);
        assert_eq!(parse_clock("13:00 PM"), None);
        assert_eq!(parse_clock("noon"), None);
    }

    #[test]
    fn results_in_the_webs_words() {
        assert_eq!(
            backfill_words(
                &json!({"windows_fetched": 2, "coverage_start": "2026-06-01",
                "imported": 40, "backfill_complete": false, "qif_overlap": {}})
            ),
            "Fetched 2 windows back to Jun 1, 2026 — 40 imported. Run again to continue."
        );
        assert_eq!(
            refetch_words(
                &json!({"start": "2026-12-01", "end": "2026-12-24", "imported": 3,
                "skipped": 10, "accounts": ["assets.checking", "assets.savings"]})
            ),
            "Dec 1, 2026 to Dec 24, 2026: 3 imported, 10 already in the ledger (2 accounts)."
        );
        let (ok, words) = gap_repair_words(&json!({"accounts": ["assets.checking"],
            "start": "2026-12-01", "end": "2026-12-03", "imported": 1, "deferred": null,
            "unreachable_before": null}))
        .unwrap();
        assert!(ok);
        assert_eq!(
            words,
            "Recovered from an outage: re-fetched Dec 1, 2026 to Dec 3, 2026 for Checking, 1 transaction imported."
        );
        let (ok, words) = gap_repair_words(&json!({"accounts": ["assets.checking"],
            "start": "2026-12-01", "end": "2026-12-03", "deferred": "rate_budget"}))
        .unwrap();
        assert!(!ok);
        assert!(words.contains("today's fetch budget is spent"));
        assert_eq!(gap_repair_words(&Value::Null), None);
        assert_eq!(
            plaid_link_words(&json!({"state": "duplicate", "institution": "Example Brokerage"})),
            "Example Brokerage is already linked: use Repair on it instead."
        );
    }
}
