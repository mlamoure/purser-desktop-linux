//! Settings › Categories and Settings › Rules (review finding G10; design P5; the web's
//! `pages/settings/Categories.tsx`, `Rules.tsx`, `AiCategorization.tsx`).
//!
//! - Categories: the category set as an indented tree (roots, groups, categories) with the
//!   type of each root, the classifier's description under each name, and a row menu (Edit…,
//!   Add group… or Add category…, Delete…); the path is on the row's detail (the Edit sheet).
//!   An administrator also has the review flag as a settings line. AI categorization is the
//!   section's second tab (`ai.rs`).
//! - Rules: one tab per kind (Categorize, Rename, Transfers, each with its live rules' count),
//!   what the kind does, the rules as a table with a state pill, how often and when each last
//!   applied in words, and a row menu (Pause or Resume, As stored, Show its links, Edit…,
//!   Delete…); a draft's Activate stays a button. Deleted rules are behind a disclosure. A
//!   transfer rule is edited in the sheet with the web's hints, and saving or activating one
//!   that links pairs now asks first, naming the count.
//!
//! The server enforces access, validates conditions and counts what a change would link.
mod ai;
mod model;

use crate::commands::{
    CollapseItem, EditItem, ExpandItem, OpenItem, OpenMenu, SelectFirst, SelectLast, SelectNext,
    SelectPrev,
};
use crate::kit::{
    self,
    controls::{self, Kind as ButtonKind, Tone},
    date_field::DateField,
    dialog::Confirm,
    field::{Choice, Field, Opt},
    menu::{At, Item, Menu},
    notice::{Notice, error_sentence},
    sheet::{Return, Sheet},
    table::{Align, Column, Row, Table, Width},
    values,
};
use crate::nav::Route;
use crate::pages::connections::general::help_text;
use crate::pages::settings::{self, Line, send};
use crate::pages::spending::shared::{Data, Report, list, on_session_change, txt};
use crate::pages::{Page, ViewState};
use crate::shell::{agent_panel::Anchor, state::AppState};
use crate::ui::{self, PressExt as _};
use gpui::{
    AnyElement, App, Context, Entity, FocusHandle, Focusable, Render, Window, div, prelude::*, rems,
};
use gpui_component::input::{Input, InputState};
use model::{confirm_count, kind, link_question, sentence, state_name};
use reqwest::Method;
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::rc::Rc;

pub(crate) fn money(v: &Value) -> String {
    values::money(v.as_str(), "USD")
}

const TREE_HELP: &str = "Categories are a curated, finite set. Descriptions are written for the \
    AI classifier — say what belongs and what does not. Deleting is only possible while a \
    category is unused; rename instead once it carries history.";
const REVIEW_HELP: &str = "The flag clears as soon as a rule, Purser's memory of the payee, the AI \
    categorizer, you or your agent gives the transaction a category. Reconciliation adjustments \
    are flagged whatever this says.";

/// What each kind of rule does (the web's `GROUPS`).
fn kind_help(kind: &str) -> &'static str {
    match kind {
        "transfer_link" => {
            "Pairs of transactions on two of your accounts that Purser links as \
            one transfer, or a split's account line and the bank transaction that matches it. Made when \
            you tick \"Link these automatically from now on\" as you link two transactions."
        }
        "rename" => "Payees a rule renames as transactions arrive.",
        _ => {
            "Transactions a rule files to a category (or marks as a securities trade) as they \
            arrive. In evaluation order: within a kind, the first match wins."
        }
    }
}

/// A rule's state as a pill.
fn state_tone(state: &str) -> Tone {
    match state {
        "active" => Tone::Positive,
        "draft" => Tone::Warning,
        _ => Tone::Neutral,
    }
}

/// "Applied 3 times · last on Dec 19, 2026" (transfers: "Linked").
pub fn applied_words(rule: &Value) -> String {
    let n = rule["applied_count"].as_i64().unwrap_or(0);
    let verb = if rule["type"] == "transfer_link" {
        "Linked"
    } else {
        "Applied"
    };
    let mut out = format!("{verb} {}", values::plural(n, "time", "times"));
    if let Some(day) = rule["last_applied_at"].as_str().filter(|d| d.len() >= 10) {
        out.push_str(&format!(" · last on {}", values::date(&day[..10])));
    }
    out
}

/// One row of the category tree.
#[derive(Clone, Debug)]
pub struct Node {
    pub category: Value,
    pub depth: usize,
    pub has_children: bool,
}

/// The categories as the tree shows them, parents before their children, each level by name;
/// rows under a closed parent are left out.
pub fn tree(categories: &[Value], closed: &BTreeSet<String>) -> Vec<Node> {
    let mut sorted: Vec<&Value> = categories.iter().collect();
    sorted.sort_by_key(|c| txt(c, "path").to_string());
    let children = |path: &str| -> Vec<&Value> {
        let depth = path.matches('.').count() + 1;
        let mut out: Vec<&Value> = sorted
            .iter()
            .copied()
            .filter(|c| {
                let p = txt(c, "path");
                p.starts_with(&format!("{path}.")) && p.matches('.').count() == depth
            })
            .collect();
        out.sort_by_key(|c| txt(c, "name").to_lowercase());
        out
    };
    fn walk<'a>(
        c: &'a Value,
        depth: usize,
        children: &dyn Fn(&str) -> Vec<&'a Value>,
        closed: &BTreeSet<String>,
        out: &mut Vec<Node>,
    ) {
        let path = txt(c, "path");
        let kids = children(path);
        out.push(Node {
            category: c.clone(),
            depth,
            has_children: !kids.is_empty(),
        });
        if !closed.contains(path) {
            for k in kids {
                walk(k, depth + 1, children, closed, out);
            }
        }
    }
    let mut out = Vec::new();
    let roots: Vec<&Value> = sorted
        .iter()
        .copied()
        .filter(|c| !txt(c, "path").contains('.'))
        .collect();
    for r in roots {
        walk(r, 0, &children, closed, &mut out);
    }
    out
}

#[derive(Clone, Debug, PartialEq)]
enum Edit {
    /// Edit a category (its id), or add one under it.
    Category {
        id: String,
        add: bool,
    },
    Transfer(String),
    Review,
    Ai(ai::Part),
}

/// A question the page asks first.
#[derive(Clone, Debug, PartialEq)]
enum Ask {
    DeleteCategory(String),
    DeleteRule(String),
    /// Activate a transfer rule that links `count` pairs now.
    Activate(String, u64),
    Unlink {
        rule: String,
        path: String,
        method: &'static str,
        label: &'static str,
    },
}

#[derive(Clone, Debug, PartialEq)]
enum MenuItem {
    Edit,
    Add,
    Delete,
    Pause,
    Resume,
    Stored,
    Links,
}

struct Form {
    edit: Edit,
    inputs: Vec<Entity<InputState>>,
    choices: Vec<Choice>,
    dates: Vec<Entity<DateField>>,
    flag: bool,
    /// A transfer rule's change links pairs now: the count to confirm.
    count: Option<u64>,
    error: Option<String>,
    busy: bool,
    ai: Option<ai::Draft>,
}

/// What a tab keeps for Back and Forward.
struct View(usize, BTreeSet<String>, bool);

pub struct RulesPage {
    state: Entity<AppState>,
    section: String,
    focus: FocusHandle,
    sheet_focus: FocusHandle,
    confirm_focus: FocusHandle,
    back: Return,
    data: Data,
    focused: usize,
    closed: BTreeSet<String>,
    show_deleted: bool,
    stored: Option<String>,
    links: Option<String>,
    form: Option<Form>,
    ask: Option<Ask>,
    menu: Option<(String, Menu<MenuItem>)>,
    result: Option<(bool, String)>,
    /// The AI tab's last check (Find models, Test connection).
    check: Option<Value>,
    saved: Option<&'static str>,
    anchors: settings::Anchors,
}

impl Report for RulesPage {
    fn reads(&mut self) -> &mut Data {
        &mut self.data
    }
    fn changed(&mut self, _: &str, _: &mut Context<Self>) {}
}

impl RulesPage {
    pub fn new(
        state: Entity<AppState>,
        section: String,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut p = Self {
            state: state.clone(),
            section,
            focus: cx.focus_handle().tab_stop(true),
            sheet_focus: cx.focus_handle(),
            confirm_focus: cx.focus_handle(),
            back: Return::default(),
            data: Data::default(),
            focused: 0,
            closed: BTreeSet::new(),
            show_deleted: false,
            stored: None,
            links: None,
            form: None,
            ask: None,
            menu: None,
            result: None,
            check: None,
            saved: None,
            anchors: Default::default(),
        };
        on_session_change(&state, cx, |p: &mut Self| {
            p.data.clear();
            p.form = None;
            p.ask = None;
            p.result = None;
        });
        cx.observe_global::<crate::reads::Reads>(|p, cx| p.watch(cx))
            .detach();
        settings::on_admin(cx, Self::watch_admin);
        p.watch(cx);
        p
    }

    fn admin(&self, cx: &App) -> bool {
        settings::is_admin(cx)
    }

    fn categories_tab(&self) -> bool {
        self.section == "categories"
    }

    fn ai_tab(&self) -> bool {
        self.section == "categories/ai"
    }

    /// The administrator's read (the AI settings, the review flag).
    fn watch_admin(&mut self, cx: &mut Context<Self>) {
        if self.admin(cx) && !self.data.watches("config") {
            self.data.watch("config", "/config", cx);
        }
    }

    fn watch(&mut self, cx: &mut Context<Self>) {
        // A new source: every read again.
        self.data.remove("config");
        self.data.watch("categories", "/categories", cx);
        self.watch_admin(cx);
        if self.ai_tab() {
            self.data.watch("status", "/categorize/status", cx);
        } else if !self.categories_tab() {
            self.data.watch("rules", "/rules", cx);
            self.data.watch(
                "accounts",
                "/accounts?include_hidden=true&include_closed=true",
                cx,
            );
        }
    }

    fn refresh(cx: &mut App) {
        for path in [
            "/categories",
            "/rules",
            "/attention/summary",
            "/accounts",
            "/config",
            "/categorize/status",
        ] {
            crate::reads::refresh(path, cx);
        }
    }

    fn name_of(&self, path: &str) -> String {
        list(self.data.get("categories"))
            .iter()
            .chain(list(self.data.get("accounts")))
            .find(|c| txt(c, "path") == path)
            .map(|c| txt(c, "name").to_string())
            .unwrap_or_else(|| values::path_leaf(path))
    }

    fn names(&self) -> values::Names {
        values::Names::new(
            list(self.data.get("categories"))
                .iter()
                .chain(list(self.data.get("accounts")))
                .map(|c| (txt(c, "path").to_string(), txt(c, "name").to_string())),
        )
    }

    fn nodes(&self) -> Vec<Node> {
        tree(list(self.data.get("categories")), &self.closed)
    }

    /// The rules of this tab's kind, live or deleted.
    fn rules(&self, deleted: bool) -> Vec<Value> {
        list(self.data.get("rules"))
            .iter()
            .filter(|r| r["type"] == kind(&self.section) && (r["state"] == "archived") == deleted)
            .cloned()
            .collect()
    }

    /// The rows the keyboard moves through: tree nodes, or live then shown deleted rules.
    fn len(&self) -> usize {
        if self.categories_tab() {
            self.nodes().len()
        } else {
            self.rules(false).len()
                + if self.show_deleted {
                    self.rules(true).len()
                } else {
                    0
                }
        }
    }

    fn focused_rule(&self) -> Option<Value> {
        let mut all = self.rules(false);
        if self.show_deleted {
            all.extend(self.rules(true));
        }
        all.get(self.focused).cloned()
    }

    fn category(&self, id: &str) -> Option<Value> {
        list(self.data.get("categories"))
            .iter()
            .find(|c| txt(c, "id") == id)
            .cloned()
    }

    fn move_by(&mut self, by: isize, cx: &mut Context<Self>) {
        self.focused = kit::table::moved(self.focused, by, self.len());
        cx.notify();
    }

    // ---- writes -------------------------------------------------------------------------------

    #[allow(clippy::too_many_arguments)]
    fn write(
        &mut self,
        method: Method,
        path: String,
        body: Option<Value>,
        done: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(f) = &mut self.form {
            f.busy = true;
            f.error = None;
        }
        cx.notify();
        let p2 = path.clone();
        let b2 = body.clone();
        send(
            &self.state,
            method.clone(),
            path,
            body,
            window,
            cx,
            move |p: &mut Self, answer, window, cx| {
                match answer {
                    Ok(_) => {
                        if p.form.is_some() {
                            p.form = None;
                            p.back.restore(&p.focus, window, cx);
                        }
                        p.result = (!done.is_empty()).then(|| (true, done.to_string()));
                        Self::refresh(cx);
                    }
                    Err(e) => {
                        let raw = e.to_string();
                        // A transfer rule's change that would link pairs now is confirmed with the
                        // server's own count (the web's `confirmCount`).
                        if p2.starts_with("/rules/")
                            && let Some(count) = confirm_count(&raw)
                        {
                            if count == 0 {
                                let mut body = b2.clone().unwrap_or(json!({}));
                                body["confirm_links"] = json!(0);
                                p.write(method.clone(), p2.clone(), Some(body), done, window, cx);
                                return;
                            }
                            if p2.ends_with("/state") {
                                let id = p2
                                    .trim_start_matches("/rules/")
                                    .trim_end_matches("/state")
                                    .to_string();
                                p.ask = Some(Ask::Activate(id, count));
                                window.focus(&p.confirm_focus, cx);
                            } else if let Some(f) = &mut p.form {
                                f.busy = false;
                                f.count = Some(count);
                            }
                            cx.notify();
                            return;
                        }
                        let sentence = error_sentence(&e).0;
                        match &mut p.form {
                            Some(f) => {
                                f.busy = false;
                                f.error = Some(sentence);
                            }
                            None => p.result = Some((false, sentence)),
                        }
                    }
                }
                cx.notify();
            },
        );
    }

    fn set_state(
        &mut self,
        id: &str,
        state: &str,
        confirm: Option<u64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut body = json!({"state": state});
        if let Some(n) = confirm {
            body["confirm_links"] = json!(n);
        }
        let done = match state {
            "archived" => "Rule deleted.",
            "disabled" => "Rule paused.",
            _ => "Rule active.",
        };
        self.write(
            Method::POST,
            format!("/rules/{id}/state"),
            Some(body),
            done,
            window,
            cx,
        );
    }

    // ---- sheets -------------------------------------------------------------------------------

    fn open(&mut self, edit: Edit, window: &mut Window, cx: &mut Context<Self>) {
        self.back.remember(window, cx);
        self.result = None;
        self.saved = None;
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
            flag: false,
            count: None,
            error: None,
            busy: false,
            ai: None,
        };
        match &edit {
            Edit::Category { id, add } => {
                let c = self.category(id).unwrap_or(Value::Null);
                let (name, description) = if *add {
                    ("", "")
                } else {
                    (txt(&c, "name"), txt(&c, "description"))
                };
                form.inputs.push(text(name, false, window, cx));
                form.inputs.push(text(description, false, window, cx));
            }
            Edit::Review => {
                form.flag = self.data.get("config")["values"]["review_uncategorized"] == true;
            }
            Edit::Transfer(id) => {
                let r = list(self.data.get("rules"))
                    .iter()
                    .find(|r| txt(r, "id") == id)
                    .cloned()
                    .unwrap_or(Value::Null);
                let accounts: Vec<Opt> = list(self.data.get("accounts"))
                    .iter()
                    .filter(|a| a["is_virtual"] != true && a["closed_at"].is_null())
                    .map(|a| Opt::new(txt(a, "id"), txt(a, "name").to_string()))
                    .collect();
                form.choices.push(Choice::new(
                    accounts.clone(),
                    txt(&r, "pair_account_a"),
                    true,
                    window,
                    cx,
                    notify,
                ));
                form.choices.push(Choice::new(
                    accounts,
                    txt(&r, "pair_account_b"),
                    true,
                    window,
                    cx,
                    notify,
                ));
                let mut who = vec![Opt::new("any", "Any payee")];
                if !r["payee_scope_id"].is_null() {
                    who.push(Opt::new(
                        "payee",
                        format!("The payee {} and its aliases", txt(&r, "payee_scope")),
                    ));
                }
                who.push(Opt::new("prefix", "The payee starts with"));
                let chosen = if !r["payee_prefix"].is_null() {
                    "prefix"
                } else if !r["payee_scope_id"].is_null() {
                    "payee"
                } else {
                    "any"
                };
                form.choices
                    .push(Choice::new(who, chosen, false, window, cx, notify));
                form.inputs
                    .push(text(txt(&r, "payee_prefix"), false, window, cx));
                form.inputs
                    .push(text(txt(&r, "amount_exact"), false, window, cx));
                let days = r["own_window_days"]
                    .as_u64()
                    .map(|d| d.to_string())
                    .unwrap_or_default();
                form.inputs.push(text(&days, false, window, cx));
                let today = crate::bills::dates::today();
                let start = r["effective_from"].as_str().map(str::to_string);
                form.dates
                    .push(cx.new(|cx| DateField::new("Starts on", start, &today, window, cx)));
            }
            Edit::Ai(part) => {
                let draft = ai::Draft::new(*part, self.data.get("config"), window, cx);
                form.ai = Some(draft);
            }
        }
        if let Some(d) = form.ai.as_ref() {
            d.focus(window, cx);
        } else if let Some(i) = form.inputs.first() {
            i.update(cx, |i, cx| i.focus(window, cx));
        } else if let Some(c) = form.choices.first() {
            c.focus(window, cx);
        } else {
            window.focus(&self.sheet_focus, cx);
        }
        self.form = Some(form);
        cx.notify();
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.form = None;
        self.check = None;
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

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(form) = &self.form else { return };
        if form.busy {
            return;
        }
        match form.edit.clone() {
            Edit::Category { id, add } => {
                let name = self.input(0, cx);
                let description = self.input(1, cx);
                if name.is_empty() {
                    return self.fail("Enter a category name.".into(), cx);
                }
                let Some(c) = self.category(&id) else { return };
                if add {
                    let body = json!({"name": name, "description": (!description.is_empty()).then_some(description),
                        "type": c["type"], "parent_id": c["id"], "currency": "USD"});
                    self.write(
                        Method::POST,
                        "/categories".into(),
                        Some(body),
                        "Category added.",
                        window,
                        cx,
                    );
                } else {
                    let body = json!({"name": name, "description": description});
                    self.write(
                        Method::PATCH,
                        format!("/categories/{id}"),
                        Some(body),
                        "Saved.",
                        window,
                        cx,
                    );
                }
            }
            Edit::Review => {
                let flag = form.flag;
                self.saved = Some("review");
                self.write(
                    Method::PUT,
                    "/config".into(),
                    Some(json!({"review_uncategorized": flag})),
                    "",
                    window,
                    cx,
                );
            }
            Edit::Transfer(id) => {
                let (a, b, who) = (self.choice(0, cx), self.choice(1, cx), self.choice(2, cx));
                if a.is_empty() || b.is_empty() {
                    return self.fail("Choose both accounts.".into(), cx);
                }
                if a == b {
                    return self.fail("Choose two different accounts.".into(), cx);
                }
                let prefix = self.input(0, cx);
                if who == "prefix" && prefix.is_empty() {
                    return self.fail("Enter the first part of a payee's name.".into(), cx);
                }
                let exact = self.input(1, cx);
                if let Some(problem) = (!exact.is_empty())
                    .then(|| kit::field::money_problem(&exact))
                    .flatten()
                {
                    return self.fail(problem.into(), cx);
                }
                let days = self.input(2, cx);
                let days = if days.is_empty() {
                    None
                } else {
                    match days.parse::<u32>().ok().filter(|d| *d <= 14) {
                        Some(d) => Some(d),
                        None => {
                            return self.fail(
                                "Days apart must be a whole number from 0 to 14.".into(),
                                cx,
                            );
                        }
                    }
                };
                let start = match form.dates[0].read(cx).current(cx) {
                    Ok(d) => d,
                    Err(e) => return self.fail(e, cx),
                };
                let r = list(self.data.get("rules"))
                    .iter()
                    .find(|r| txt(r, "id") == id)
                    .cloned()
                    .unwrap_or(Value::Null);
                let restricted = who == "prefix";
                let mut body = json!({
                    "pair_account_a": a, "pair_account_b": b,
                    "payee_scope_id": if who == "payee" { r["payee_scope_id"].clone() } else { Value::Null },
                    "match_field": restricted.then_some("payee"), "match_mode": restricted.then_some("prefix"),
                    "match_text": restricted.then_some(prefix),
                    "amount_exact": (!exact.is_empty()).then_some(exact),
                    "window_days": days, "effective_from": start,
                });
                if let Some(n) = form.count {
                    body["confirm_links"] = json!(n);
                }
                self.write(
                    Method::PATCH,
                    format!("/rules/{id}"),
                    Some(body),
                    "Saved.",
                    window,
                    cx,
                );
            }
            Edit::Ai(part) => {
                let Some(draft) = form.ai.as_ref() else {
                    return;
                };
                match draft.body(part, self.data.get("config"), cx) {
                    Ok(body) => {
                        self.saved = Some(part.key());
                        self.write(Method::PUT, "/config".into(), Some(body), "", window, cx);
                    }
                    Err(e) => self.fail(e, cx),
                }
            }
        }
    }

    // ---- menus --------------------------------------------------------------------------------

    fn category_menu(&self, node: &Node) -> Vec<Item<MenuItem>> {
        let mut items = vec![];
        if node.depth > 0 {
            items.push(Item::new(MenuItem::Edit, "edit", "Edit…").key("e"));
        }
        match node.depth {
            0 => items.push(Item::new(MenuItem::Add, "add", "Add group…")),
            1 => items.push(Item::new(MenuItem::Add, "add", "Add category…")),
            _ => {}
        }
        if node.depth > 0 {
            items.push(Item::new(MenuItem::Delete, "delete", "Delete…").destructive());
        }
        items
    }

    fn rule_menu(&self, r: &Value) -> Vec<Item<MenuItem>> {
        let state = txt(r, "state");
        let mut items = vec![];
        if state == "archived" {
            return vec![Item::new(
                MenuItem::Stored,
                "stored",
                if self.stored.as_deref() == Some(txt(r, "id")) {
                    "Hide as stored"
                } else {
                    "As stored"
                },
            )];
        }
        if r["type"] == "transfer_link" {
            items.push(Item::new(MenuItem::Edit, "edit", "Edit…").key("e"));
        }
        match state {
            "active" => items.push(Item::new(MenuItem::Pause, "pause", "Pause")),
            "disabled" => items.push(Item::new(MenuItem::Resume, "resume", "Resume")),
            _ => {}
        }
        if r["type"] == "transfer_link" {
            let open = self.links.as_deref() == Some(txt(r, "id"));
            items.push(Item::new(
                MenuItem::Links,
                "links",
                if open {
                    "Hide its links"
                } else {
                    "Show its links"
                },
            ));
        } else {
            let open = self.stored.as_deref() == Some(txt(r, "id"));
            items.push(Item::new(
                MenuItem::Stored,
                "stored",
                if open { "Hide as stored" } else { "As stored" },
            ));
        }
        items.push(Item::new(MenuItem::Delete, "delete", "Delete…").destructive());
        items
    }

    fn open_menu(&mut self, at: Option<At>, window: &mut Window, cx: &mut Context<Self>) {
        let (id, items, name) = if self.categories_tab() {
            let Some(node) = self.nodes().get(self.focused).cloned() else {
                return;
            };
            (
                txt(&node.category, "id").to_string(),
                self.category_menu(&node),
                txt(&node.category, "name").to_string(),
            )
        } else {
            let Some(r) = self.focused_rule() else { return };
            (
                txt(&r, "id").to_string(),
                self.rule_menu(&r),
                self.rule_words(&r).0,
            )
        };
        if items.is_empty() {
            return;
        }
        let key = format!(
            "{}-{}",
            if self.categories_tab() { "cat" } else { "rule" },
            self.focused
        );
        let at = at.unwrap_or_else(|| settings::below(&self.anchors, &key, window));
        let menu = Menu::open(items, at, window, cx)
            .named("rules-menu", format!("More actions for {name}"));
        self.menu = Some((id, menu));
        cx.notify();
    }

    fn close_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((_, m)) = self.menu.take() {
            m.close(&self.focus, window, cx);
        }
        cx.notify();
    }

    fn choose(&mut self, item: MenuItem, window: &mut Window, cx: &mut Context<Self>) {
        let Some((id, menu)) = self.menu.take() else {
            return;
        };
        menu.close(&self.focus, window, cx);
        if self.categories_tab() {
            match item {
                MenuItem::Edit => self.open(Edit::Category { id, add: false }, window, cx),
                MenuItem::Add => self.open(Edit::Category { id, add: true }, window, cx),
                MenuItem::Delete => self.ask(Ask::DeleteCategory(id), window, cx),
                _ => {}
            }
            return;
        }
        match item {
            MenuItem::Edit => self.open(Edit::Transfer(id), window, cx),
            MenuItem::Pause => self.set_state(&id, "disabled", None, window, cx),
            MenuItem::Resume => self.set_state(&id, "active", None, window, cx),
            MenuItem::Stored => {
                self.stored = (self.stored.as_deref() != Some(&id)).then_some(id);
                cx.notify();
            }
            MenuItem::Links => {
                let open = self.links.as_deref() == Some(&id);
                self.data.remove("links");
                self.links = (!open).then(|| id.clone());
                if !open {
                    self.data.watch("links", &format!("/rules/{id}/links"), cx);
                }
                cx.notify();
            }
            MenuItem::Delete => self.ask(Ask::DeleteRule(id), window, cx),
            MenuItem::Add => {}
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
            Ask::DeleteCategory(id) => self.write(
                Method::DELETE,
                format!("/categories/{id}"),
                None,
                "Category deleted.",
                window,
                cx,
            ),
            Ask::DeleteRule(id) => self.set_state(&id, "archived", None, window, cx),
            Ask::Activate(id, n) => self.set_state(&id, "active", Some(n), window, cx),
            Ask::Unlink {
                path,
                method,
                label,
                ..
            } => {
                let method = if method == "DELETE" {
                    Method::DELETE
                } else {
                    Method::POST
                };
                let done = if label == "Undo match" {
                    "Match undone."
                } else {
                    "Unlinked."
                };
                self.write(method, path, None, done, window, cx);
                if let Some(id) = self.links.clone() {
                    self.data.watch("links", &format!("/rules/{id}/links"), cx);
                }
            }
        }
    }

    fn ask_words(&self, ask: &Ask) -> (String, String, bool) {
        match ask {
            Ask::DeleteCategory(id) => {
                let c = self.category(id).unwrap_or(Value::Null);
                (
                    format!(
                        "Delete {}? Only possible while unused.",
                        self.names().with_parents(txt(&c, "path"))
                    ),
                    "Delete".into(),
                    true,
                )
            }
            Ask::DeleteRule(id) => {
                let transfer = list(self.data.get("rules"))
                    .iter()
                    .any(|r| txt(r, "id") == id && r["type"] == "transfer_link");
                (
                    if transfer {
                        "Delete this rule? It stops linking at once; the links it made stay.".into()
                    } else {
                        "Delete this rule? It stops running immediately.".into()
                    },
                    "Delete".into(),
                    true,
                )
            }
            Ask::Activate(_, n) => (
                link_question("/state", *n).unwrap_or_default(),
                format!(
                    "Link {} and activate",
                    values::plural(*n as i64, "pair", "pairs")
                ),
                false,
            ),
            Ask::Unlink { label, .. } => (
                format!("{label} these transactions?"),
                (*label).into(),
                true,
            ),
        }
    }

    // ---- drawing ------------------------------------------------------------------------------

    /// A rule's When and Then, in words with names.
    fn rule_words(&self, r: &Value) -> (String, String) {
        let s = sentence(r, |path| self.name_of(path));
        match s.split_once(" → ") {
            Some((when, then)) => {
                let mut then = then.to_string();
                if let Some(first) = then.get_mut(0..1) {
                    first.make_ascii_uppercase();
                }
                let mut when = when.to_string();
                if let Some(first) = when.get_mut(0..1) {
                    first.make_ascii_uppercase();
                }
                (when, then)
            }
            None => (s, String::new()),
        }
    }

    fn tree_table(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let t = crate::appearance::tokens(cx);
        let secondary = crate::appearance::hsla(t.text_secondary);
        let nodes = self.nodes();
        let n = nodes.len();
        let columns = vec![
            Column::fill("name", "Category"),
            Column::new("type", "Type", Width::Fixed(rems(6.)), Align::Start),
        ];
        let rows = nodes
            .iter()
            .enumerate()
            .map(|(ix, node)| {
                let c = &node.category;
                let name = txt(c, "name").to_string();
                let path = txt(c, "path").to_string();
                let income = txt(c, "type") == "category_income";
                let description = txt(c, "description").to_string();
                let open = node.has_children.then(|| !self.closed.contains(&path));
                let toggle_path = path.clone();
                let has_menu = !self.category_menu(node).is_empty();
                Row::item(
                    format!("cat-{ix}"),
                    format!(
                        "{name}{}",
                        if node.depth == 0 {
                            if income { ", income" } else { ", expense" }
                        } else {
                            ""
                        }
                    ),
                )
                .depth(node.depth)
                .open(open)
                .cell(
                    div()
                        .flex()
                        .flex_col()
                        .min_w_0()
                        .py_1()
                        .child(
                            div()
                                .truncate()
                                .when(node.depth < 2, |d| d.font_weight(gpui::FontWeight::MEDIUM))
                                .child(name.clone()),
                        )
                        .when(!description.is_empty(), |d| {
                            d.child(
                                div()
                                    .text_xs()
                                    .text_color(secondary)
                                    .truncate()
                                    .child(description),
                            )
                        }),
                )
                .cell(if node.depth == 0 {
                    controls::state_pill(
                        if income { "Income" } else { "Expense" },
                        Tone::Neutral,
                        cx,
                    )
                    .into_any_element()
                } else {
                    div().into_any_element()
                })
                .when(has_menu, |row| {
                    row.end(settings::anchored(
                        &self.anchors,
                        format!("cat-{ix}"),
                        controls::button(format!("cat-{ix}-more"), "⋯", ButtonKind::Quiet)
                            .accessibility_label(format!("More actions for {name}"))
                            .on_press(ui::pressed(cx, move |p: &mut Self, w, cx| {
                                p.focused = ix;
                                w.focus(&p.focus, cx);
                                p.open_menu(None, w, cx)
                            })),
                    ))
                })
                .on_toggle(Rc::new(ui::pressed(cx, move |p: &mut Self, _, cx| {
                    if !p.closed.remove(&toggle_path) {
                        p.closed.insert(toggle_path.clone());
                    }
                    cx.notify();
                })))
                .on_press(Rc::new(ui::pressed(cx, move |p: &mut Self, w, cx| {
                    p.focused = ix;
                    w.focus(&p.focus, cx);
                    cx.notify();
                })))
            })
            .collect();
        Table::new("categories", "Categories", columns)
            .rows(rows)
            .focused((n > 0).then(|| self.focused.min(n - 1)))
            .track_focus(&self.focus)
            .end_width(rems(2.5))
            .empty("No categories yet.")
            .render(window, cx)
            .on_action(cx.listener(|p, _: &SelectNext, _, cx| p.move_by(1, cx)))
            .on_action(cx.listener(|p, _: &SelectPrev, _, cx| p.move_by(-1, cx)))
            .on_action(cx.listener(|p, _: &SelectFirst, _, cx| p.move_by(isize::MIN / 2, cx)))
            .on_action(cx.listener(|p, _: &SelectLast, _, cx| p.move_by(isize::MAX / 2, cx)))
            .on_action(cx.listener(|p, _: &ExpandItem, _, cx| p.expand(true, cx)))
            .on_action(cx.listener(|p, _: &CollapseItem, _, cx| p.expand(false, cx)))
            .on_action(cx.listener(|p, _: &OpenItem, w, cx| p.open_menu(None, w, cx)))
            .on_action(cx.listener(|p, _: &OpenMenu, w, cx| p.open_menu(None, w, cx)))
            .on_action(cx.listener(|p, _: &EditItem, w, cx| {
                if let Some(node) = p.nodes().get(p.focused).filter(|n| n.depth > 0) {
                    let id = txt(&node.category, "id").to_string();
                    p.open(Edit::Category { id, add: false }, w, cx)
                }
            }))
            .on_mouse_down(
                gpui::MouseButton::Right,
                cx.listener(|p, e: &gpui::MouseDownEvent, w, cx| {
                    p.open_menu(Some(At::Pointer(e.position)), w, cx);
                    cx.stop_propagation();
                }),
            )
            .into_any_element()
    }

    /// → opens the focused group or steps into it; ← closes it or goes to its parent.
    fn expand(&mut self, open: bool, cx: &mut Context<Self>) {
        let nodes = self.nodes();
        let Some(node) = nodes.get(self.focused) else {
            return;
        };
        let path = txt(&node.category, "path").to_string();
        let is_open = node.has_children && !self.closed.contains(&path);
        if open {
            if node.has_children && !is_open {
                self.closed.remove(&path);
            } else if is_open {
                self.focused += 1;
            }
        } else if is_open {
            self.closed.insert(path);
        } else if let Some((parent, _)) = path.rsplit_once('.')
            && let Some(ix) = nodes
                .iter()
                .position(|n| txt(&n.category, "path") == parent)
        {
            self.focused = ix;
        }
        cx.notify();
    }

    fn rules_table(
        &self,
        deleted: bool,
        offset: usize,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = crate::appearance::tokens(cx);
        let secondary = crate::appearance::hsla(t.text_secondary);
        let rules = self.rules(deleted);
        let transfer = kind(&self.section) == "transfer_link";
        // A rule's facts (priority, how often and when it applied) are a line under its words,
        // so the words keep the room in a narrow page.
        let mut columns = vec![Column::fill("rule", "Rule")];
        columns.push(Column::new(
            "state",
            "State",
            Width::Fixed(rems(5.5)),
            Align::Start,
        ));
        let focus_here = self.focus.contains_focused(window, cx);
        let rows = rules
            .iter()
            .enumerate()
            .map(|(i, r)| {
                let ix = offset + i;
                let id = txt(r, "id").to_string();
                let (when, then) = self.rule_words(r);
                let state = txt(r, "state");
                let mut row = Row::item(
                    format!("rule-{ix}"),
                    format!("{when} {then}, {}", state_name(state)),
                );
                let stored = (self.stored.as_deref() == Some(&id))
                    .then(|| format!("{} {}", txt(r, "predicate"), txt(r, "action")));
                let closed = (r["target_closed"] == true)
                    .then_some("This rule files nothing because its target account is closed.");
                if transfer {
                    row = row.cell(
                        div()
                            .flex()
                            .flex_col()
                            .min_w_0()
                            .py_1()
                            .whitespace_normal()
                            .child(div().child(match r["sentence"].as_str() {
                                Some(s) => s.to_string(),
                                None => format!("{when} → {then}"),
                            }))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(secondary)
                                    .child(applied_words(r)),
                            ),
                    );
                } else {
                    let facts = format!(
                        "Priority {} · {}",
                        r["priority"].as_i64().unwrap_or(0),
                        applied_words(r)
                    );
                    row = row.cell(
                        div()
                            .flex()
                            .flex_col()
                            .min_w_0()
                            .py_1()
                            // A rule reads whole: its words wrap rather than end in an ellipsis.
                            .whitespace_normal()
                            .child(div().child(when.clone()))
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(secondary)
                                    .child(format!("→ {then}")),
                            )
                            .child(div().text_xs().text_color(secondary).child(facts))
                            .children(
                                stored.map(|s| div().text_xs().text_color(secondary).child(s)),
                            )
                            .children(closed.map(|c| {
                                div()
                                    .text_xs()
                                    .text_color(crate::appearance::hsla(t.warning))
                                    .child(c)
                            })),
                    );
                }
                let draft = state == "draft";
                let activate_id = id.clone();
                row.cell(div().child(controls::state_pill(
                    state_name(state).to_string(),
                    state_tone(state),
                    cx,
                )))
                .end(
                    div()
                        .flex()
                        .gap_1()
                        .when(draft, |d| {
                            d.child(
                                controls::button(
                                    format!("activate-{ix}"),
                                    "Activate",
                                    ButtonKind::Standard,
                                )
                                .on_press(ui::pressed(
                                    cx,
                                    move |p: &mut Self, w, cx| {
                                        p.set_state(&activate_id, "active", None, w, cx)
                                    },
                                )),
                            )
                        })
                        .child(settings::anchored(
                            &self.anchors,
                            format!("rule-{ix}"),
                            controls::button(format!("rule-{ix}-more"), "⋯", ButtonKind::Quiet)
                                .accessibility_label(format!("More actions for {when}"))
                                .on_press(ui::pressed(cx, move |p: &mut Self, w, cx| {
                                    p.focused = ix;
                                    w.focus(&p.focus, cx);
                                    p.open_menu(None, w, cx)
                                })),
                        )),
                )
                .on_press(Rc::new(ui::pressed(
                    cx,
                    move |p: &mut Self, w, cx| {
                        p.focused = ix;
                        w.focus(&p.focus, cx);
                        cx.notify();
                    },
                )))
            })
            .collect();
        let focused = (self.focused >= offset && self.focused < offset + rules.len() && focus_here)
            .then(|| self.focused - offset);
        let mut table = Table::new(
            if deleted { "deleted-rules" } else { "rules" },
            if deleted { "Deleted rules" } else { "Rules" },
            columns,
        )
        .rows(rows)
        .focused(focused)
        .end_width(rems(7.))
        .empty("No rules yet.");
        if !deleted {
            table = table.track_focus(&self.focus);
        }
        table.render(window, cx).into_any_element()
    }

    fn links_table(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let rule = self.links.clone()?;
        let data = self.data.get("links");
        if data.is_null() {
            return Some(
                div()
                    .text_sm()
                    .child("Loading its links…")
                    .into_any_element(),
            );
        }
        let columns = vec![
            Column::date("date", "Date"),
            Column::fill("what", "What"),
            Column::amount("amount", "Amount"),
        ];
        let rows = list(data)
            .iter()
            .enumerate()
            .map(|(i, l)| {
                let split = l["kind"] == "split";
                let label: &'static str = if split { "Undo match" } else { "Unlink" };
                let id = txt(l, if split { "merge_id" } else { "transaction_id" }).to_string();
                let what = if split {
                    "Matched to a split entry"
                } else {
                    "Linked as a transfer"
                };
                let rule = rule.clone();
                Row::item(
                    format!("link-{i}"),
                    format!(
                        "{}, {what}, {}",
                        values::date(txt(l, "date")),
                        money(&l["amount"])
                    ),
                )
                .cell(values::date(txt(l, "date")))
                .cell(what)
                .cell(money(&l["amount"]))
                .when(!id.is_empty(), |row| {
                    row.end(
                        controls::button(format!("unlink-{i}"), label, ButtonKind::Standard)
                            .on_press(ui::pressed(cx, move |p: &mut Self, w, cx| {
                                let (path, method) = if split {
                                    (format!("/merges/{id}"), "DELETE")
                                } else {
                                    (format!("/transactions/{id}/unlink-transfer"), "POST")
                                };
                                p.ask(
                                    Ask::Unlink {
                                        rule: rule.clone(),
                                        path,
                                        method,
                                        label,
                                    },
                                    w,
                                    cx,
                                )
                            })),
                    )
                })
            })
            .collect();
        Some(
            div()
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    ui::heading("rule-links", 3, "Its links")
                        .font_weight(gpui::FontWeight::SEMIBOLD),
                )
                .child(
                    Table::new("rule-links-table", "Its links", columns)
                        .rows(rows)
                        .end_width(rems(6.))
                        .empty("No link it made stands now.")
                        .render(window, cx),
                )
                .into_any_element(),
        )
    }

    fn categories_body(&self, window: &Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let secondary = crate::appearance::hsla(crate::appearance::tokens(cx).text_secondary);
        let mut out = vec![];
        if self.admin(cx) && !self.data.get("config").is_null() {
            let flag = self.data.get("config")["values"]["review_uncategorized"] == true;
            out.push(
                settings::lines(
                    "review-lines",
                    "Transactions that need review",
                    vec![Line {
                        id: "review",
                        title: "Transactions that need review".into(),
                        help: Some(REVIEW_HELP.into()),
                        value: div()
                            .child(if flag {
                                "Bank-sync transactions with no category are flagged for review"
                            } else {
                                "Bank-sync transactions with no category are not flagged"
                            })
                            .into_any_element(),
                        notice: (self.saved == Some("review") && self.form.is_none())
                            .then(|| Notice::success("review-saved", "Saved.").into_any_element()),
                        editable: true,
                    }],
                    None,
                    &self.sheet_focus,
                    settings::with_ix(cx, |p: &mut Self, _, w, cx| p.open(Edit::Review, w, cx)),
                    settings::with_ix(cx, |_: &mut Self, _, _, _| {}),
                    window,
                    cx,
                )
                .into_any_element(),
            );
        }
        out.push(
            div()
                .text_sm()
                .text_color(secondary)
                .child(TREE_HELP)
                .into_any_element(),
        );
        out.push(self.tree_table(window, cx));
        out
    }

    fn rules_body(&self, window: &Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let secondary = crate::appearance::hsla(crate::appearance::tokens(cx).text_secondary);
        let mut out = vec![
            div()
                .text_sm()
                .text_color(secondary)
                .child(kind_help(kind(&self.section)))
                .into_any_element(),
        ];
        if !self.data.answered("rules") {
            return out;
        }
        let live = self.rules(false).len();
        if live == 0 {
            out.push(div().text_sm().child("No rules yet.").into_any_element());
        } else {
            out.push(self.rules_table(false, 0, window, cx));
        }
        out.extend(self.links_table(window, cx));
        let deleted = self.rules(true).len();
        if deleted > 0 {
            let open = self.show_deleted;
            // In a row of its own width, so the disclosure starts at the left edge.
            out.push(
                div().flex().child(controls::button(
                    "show-deleted",
                    format!("{} Deleted ({deleted}): kept so the audit log and the links they made stay readable", if open { "▾" } else { "▸" }),
                    ButtonKind::Quiet,
                )
                .on_press(ui::pressed(cx, |p: &mut Self, _, cx| {
                    p.show_deleted = !p.show_deleted;
                    cx.notify();
                })))
                .into_any_element(),
            );
            if open {
                out.push(self.rules_table(true, live, window, cx));
            }
        }
        out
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
        let (mut sheet, save) = match &form.edit {
            Edit::Category { id, add } => {
                let c = self.category(id).unwrap_or(Value::Null);
                let names = self.names();
                let under = names.with_parents(txt(&c, "path"));
                let (title, subtitle) = if *add {
                    (
                        if txt(&c, "path").contains('.') {
                            "Add category"
                        } else {
                            "Add group"
                        },
                        format!("Under {under} ({})", txt(&c, "path")),
                    )
                } else {
                    ("Edit category", format!("{under} · {}", txt(&c, "path")))
                };
                (
                    Sheet::new("rules-sheet", title)
                        .context("Categories")
                        .subtitle(subtitle)
                        .child(Field::new("category-name-field", "Name").child(input(
                            0,
                            "category-name",
                            "Name",
                        )))
                        .child(
                            Field::new("category-description-field", "Description")
                                .optional()
                                .help(
                                    "For the classifier: say what belongs here and what does not.",
                                )
                                .child(input(1, "category-description", "Description")),
                        ),
                    if *add { "Create" } else { "Save" },
                )
            }
            Edit::Review => {
                let flag = form.flag;
                (
                    Sheet::new("rules-sheet", "Transactions that need review")
                        .context("Categories")
                        .child(
                            controls::toggle_chip(
                                "review-flag",
                                "Flag bank-sync transactions with no category for review",
                                flag,
                            )
                            .on_press(ui::pressed(
                                cx,
                                |p: &mut Self, _, cx| {
                                    if let Some(f) = &mut p.form {
                                        f.flag = !f.flag;
                                    }
                                    cx.notify();
                                },
                            )),
                        )
                        .child(help_text(REVIEW_HELP, cx)),
                    "Save",
                )
            }
            Edit::Transfer(_) => {
                let prefix = form.choices[2].value(cx).as_deref() == Some("prefix");
                let mut sheet = Sheet::new("rules-sheet", "Edit transfer rule")
                    .context("Transfers")
                    .child(Field::new("rule-a", "One account").child(choice(
                        0,
                        "account-a",
                        "One account",
                    )))
                    .child(
                        Field::new("rule-b", "The other account")
                            .help("Either direction: money from one to the other, or back.")
                            .child(choice(1, "account-b", "The other account")),
                    )
                    .child(Field::new("rule-who", "Who").child(choice(
                        2,
                        "rule-who-choice",
                        "Who",
                    )));
                if prefix {
                    sheet = sheet.child(
                        Field::new("rule-prefix", "The payee starts with").child(input(
                            0,
                            "prefix",
                            "Payee starts with",
                        )),
                    );
                }
                sheet = sheet
                    .child(
                        Field::new("rule-amount", "Amount")
                            .optional()
                            .help("Blank: any amount.")
                            .child(input(1, "amount", "Exact amount")),
                    )
                    .child(
                        Field::new("rule-days", "Days apart")
                            .optional()
                            .help("0 to 14. Blank: your transfer window.")
                            .child(input(2, "window", "Days apart")),
                    )
                    .child(
                        Field::new("rule-start", "Starts on")
                            .optional()
                            .help("Blank: all history.")
                            .child(form.dates[0].clone()),
                    );
                if let Some(n) = form.count {
                    sheet = sheet.note(Notice::warning(
                        "rule-count",
                        link_question("/rules/x", n).unwrap_or_default(),
                    ));
                }
                let save = match form.count {
                    Some(n) => format!(
                        "Link {} and save",
                        values::plural(n as i64, "pair", "pairs")
                    ),
                    None => "Save".into(),
                };
                return Some(self.finish(sheet, save, form, cx));
            }
            Edit::Ai(part) => {
                let draft = form.ai.as_ref()?;
                let sheet = ai::sheet(
                    draft,
                    *part,
                    self.data.get("config"),
                    self.data.get("status"),
                    self.check.as_ref(),
                    cx,
                );
                (sheet.context("Categories"), "Save")
            }
        };
        if let Some(Edit::Ai(ai::Part::Provider)) = Some(&form.edit)
            && let Some(prompt) = form
                .ai
                .as_ref()
                .and_then(|d| d.prompt(self.data.get("config"), cx))
        {
            sheet = sheet.note(Notice::warning("ai-prompt", prompt));
        }
        Some(self.finish(sheet, save.into(), form, cx))
    }

    fn finish(
        &self,
        sheet: Sheet,
        save: String,
        form: &Form,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut fields: Vec<FocusHandle> = form
            .inputs
            .iter()
            .map(|i| i.read(cx).focus_handle(cx))
            .collect();
        if let Some(d) = &form.ai {
            fields.extend(d.fields(cx));
        }
        sheet
            .focus(&self.sheet_focus)
            .next_on_enter(fields)
            .error(form.error.clone())
            .save(save, true, form.busy)
            .on_save(ui::pressed(cx, |p: &mut Self, w, cx| p.save(w, cx)))
            .on_cancel(ui::pressed(cx, |p: &mut Self, w, cx| p.close(w, cx)))
            .over_page()
            .render(cx)
            .into_any_element()
    }
}

impl Focusable for RulesPage {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Page for RulesPage {
    fn route(&self) -> Route {
        Route::Settings {
            section: self.section.clone(),
        }
    }
    fn draws_header(&self) -> bool {
        true
    }
    fn save_view(&self, _: &Window, _: &App) -> Option<ViewState> {
        Some(ViewState::new(View(
            self.focused,
            self.closed.clone(),
            self.show_deleted,
        )))
    }
    fn restore_view(&mut self, view: ViewState, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(View(focused, closed, deleted)) = view.take() {
            self.focused = focused;
            self.closed = closed;
            self.show_deleted = deleted;
            cx.notify();
        }
    }
    fn hints(&self) -> &'static [crate::commands::CommandId] {
        &[
            crate::commands::CommandId::SelectNext,
            crate::commands::CommandId::OpenMenu,
        ]
    }
    fn anchor(&self, _: &Window, _: &App) -> Option<Anchor> {
        Some(Anchor::page(&self.route()))
    }
}

impl Render for RulesPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let counts: Vec<(&str, usize)> = if self.data.answered("rules") {
            [
                ("rules", "categorize"),
                ("rules/rename", "rename"),
                ("rules/transfers", "transfer_link"),
            ]
            .iter()
            .map(|(tab, k)| {
                (
                    *tab,
                    list(self.data.get("rules"))
                        .iter()
                        .filter(|r| r["type"] == *k && r["state"] != "archived")
                        .count(),
                )
            })
            .collect()
        } else {
            vec![]
        };
        let mut body = kit::layout::reading().max_w(rems(60.));
        for (k, what) in [
            ("categories", "categories"),
            ("rules", "rules"),
            ("config", "the review setting"),
        ] {
            // The review setting is the Categories tab's; AI categorization says its own.
            if k == "config" && !self.categories_tab() {
                continue;
            }
            if let Some(e) = self.data.error(k) {
                body = body.child(Notice::failed(
                    format!("load-{k}"),
                    format!("Could not load {what}."),
                    e,
                ));
            }
        }
        if let Some((ok, words)) = &self.result {
            body = body.child(if *ok {
                Notice::success("rules-result", words.clone())
            } else {
                Notice::error("rules-result", words.clone())
            });
        }
        let parts = if self.ai_tab() {
            ai::body(self, window, cx)
        } else if self.categories_tab() {
            self.categories_body(window, cx)
        } else {
            self.rules_body(window, cx)
        };
        body = body.children(parts);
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
            Confirm::new("rules-confirm", words)
                .action(action, destructive)
                .cancel_focus(&self.confirm_focus)
                .on_answer(cx, |p: &mut Self, yes, w, cx| p.answer(yes, w, cx))
                .render(cx)
        });
        let rules_keys = !self.categories_tab() && !self.ai_tab();
        div()
            .id("settings-rules")
            .relative()
            .size_full()
            .when(rules_keys, |d| {
                d.key_context(crate::commands::LIST)
                    .on_action(cx.listener(|p, _: &SelectNext, _, cx| p.move_by(1, cx)))
                    .on_action(cx.listener(|p, _: &SelectPrev, _, cx| p.move_by(-1, cx)))
                    .on_action(
                        cx.listener(|p, _: &SelectFirst, _, cx| p.move_by(isize::MIN / 2, cx)),
                    )
                    .on_action(
                        cx.listener(|p, _: &SelectLast, _, cx| p.move_by(isize::MAX / 2, cx)),
                    )
                    .on_action(cx.listener(|p, _: &OpenItem, w, cx| p.open_menu(None, w, cx)))
                    .on_action(cx.listener(|p, _: &OpenMenu, w, cx| p.open_menu(None, w, cx)))
                    .on_action(cx.listener(|p, _: &EditItem, w, cx| {
                        if let Some(r) = p
                            .focused_rule()
                            .filter(|r| r["type"] == "transfer_link" && r["state"] != "archived")
                        {
                            p.open(Edit::Transfer(txt(&r, "id").to_string()), w, cx)
                        }
                    }))
                    .on_mouse_down(
                        gpui::MouseButton::Right,
                        cx.listener(|p, e: &gpui::MouseDownEvent, w, cx| {
                            p.open_menu(Some(At::Pointer(e.position)), w, cx);
                            cx.stop_propagation();
                        }),
                    )
            })
            .child(
                kit::layout::page("rules-page")
                    .child(settings::header(&self.section, window))
                    .children(settings::tabs(&self.section, &counts, cx))
                    .child(kit::layout::scroll("rules-scroll").child(body)),
            )
            .children(self.sheet(cx))
            .children(menu)
            .children(confirm)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cats() -> Vec<Value> {
        vec![
            json!({"id": "1", "path": "expenses", "name": "Expenses", "type": "category_expense"}),
            json!({"id": "2", "path": "expenses.food", "name": "Food"}),
            json!({"id": "3", "path": "expenses.food.groceries", "name": "Groceries"}),
            json!({"id": "4", "path": "expenses.food.dining", "name": "Dining"}),
            json!({"id": "5", "path": "income", "name": "Income", "type": "category_income"}),
            json!({"id": "6", "path": "income.salary", "name": "Salary"}),
        ]
    }

    #[test]
    fn the_tree_lists_parents_before_children_by_name() {
        let nodes = tree(&cats(), &BTreeSet::new());
        let names: Vec<(&str, usize)> = nodes
            .iter()
            .map(|n| (txt(&n.category, "name"), n.depth))
            .collect();
        assert_eq!(
            names,
            [
                ("Expenses", 0),
                ("Food", 1),
                ("Dining", 2),
                ("Groceries", 2),
                ("Income", 0),
                ("Salary", 1)
            ]
        );
        assert!(nodes[1].has_children);
        let closed = BTreeSet::from(["expenses.food".to_string()]);
        assert_eq!(tree(&cats(), &closed).len(), 4);
    }

    #[test]
    fn applied_in_words() {
        assert_eq!(
            applied_words(
                &json!({"type": "categorize", "applied_count": 3, "last_applied_at": "2026-12-19T06:30:00Z"})
            ),
            "Applied 3 times · last on Dec 19, 2026"
        );
        assert_eq!(
            applied_words(&json!({"type": "transfer_link", "applied_count": 1})),
            "Linked 1 time"
        );
    }
}
