//! Import (the web's `pages/import/*`): a CSV, QIF or Quicken for Mac file, chosen or dropped
//! on the window, previewed on the server, mapped account by account and category by category,
//! reviewed in numbers and committed in one step.
//!
//! Import uses an immutable snapshot of the file during mapping, preview and commit. The
//! preview is invalidated before edits. A failed commit is never retried automatically.
mod render;
mod words;

use crate::kit::{
    date_field::DateField,
    field::{Choice, Opt},
    sheet::Return,
};
use crate::nav::Route;
use crate::net::NetError;
use crate::pages::Page;
use crate::shell::{agent_panel::Anchor, state::AppState};
use gpui::{App, Context, Entity, FocusHandle, Focusable, PathPromptOptions, Window, prelude::*};
use gpui_component::input::{InputState, TextareaState};
use serde_json::{Value, json};
use std::sync::Arc;

#[derive(Clone)]
enum Source {
    Quicken(Vec<u8>),
    Text { kind: &'static str, content: String },
}
impl Source {
    // A selected path can be a pipe, device, or file growing during the read.
    // Read only the original size and reject a changed source before preview.
    fn read(path: &std::path::Path) -> Result<Self, String> {
        use std::io::Read;
        let read_error = |e: std::io::Error| format!("Could not read the file. {e}");
        let metadata = path.metadata().map_err(read_error)?;
        if !metadata.is_file() {
            return Err("Choose a regular data file.".into());
        }
        let mut file = std::fs::File::open(path).map_err(read_error)?;
        let opened = file.metadata().map_err(read_error)?;
        if !opened.is_file() || opened.len() != metadata.len() {
            return Err("The selected file changed. Choose it again.".into());
        }
        let size = usize::try_from(opened.len())
            .map_err(|_| "This file is too large for this computer.")?;
        let mut bytes = Vec::new();
        bytes
            .try_reserve_exact(size)
            .map_err(|_| "Not enough memory to preview this file.")?;
        (&mut file)
            .take(opened.len())
            .read_to_end(&mut bytes)
            .map_err(read_error)?;
        let after = file.metadata().map_err(read_error)?;
        if bytes.len() != size
            || opened.len() != after.len()
            || opened.modified().ok() != after.modified().ok()
        {
            return Err(
                "The file changed while being read. Close the other application and try again."
                    .into(),
            );
        }
        Self::parse(
            &path.file_name().unwrap_or_default().to_string_lossy(),
            bytes,
        )
    }
    fn parse(name: &str, bytes: Vec<u8>) -> Result<Self, String> {
        if bytes.starts_with(b"SQLite format 3\0") {
            return Ok(Self::Quicken(bytes));
        }
        let content = String::from_utf8(bytes).map_err(
            |_| "Choose the data file inside the Quicken package or a UTF-8 CSV or QIF file.",
        )?;
        if content.contains('\0') {
            return Err("Choose a UTF-8 text file or a Quicken for Mac SQLite file.".into());
        }
        if content.trim().is_empty() {
            return Err("The file is empty.".into());
        }
        let name = name.to_ascii_lowercase();
        let first = content
            .trim_start_matches('\u{feff}')
            .trim_start()
            .lines()
            .next()
            .unwrap_or_default();
        let kind = if name.ends_with(".csv")
            || (!name.ends_with(".qif") && !first.starts_with('!') && first.contains(','))
        {
            "csv"
        } else {
            "qif"
        };
        Ok(Self::Text { kind, content })
    }
    async fn send(
        &self,
        grant: &crate::grant::Grant,
        mut request: Value,
        commit: bool,
    ) -> Result<Value, NetError> {
        match self {
            Self::Quicken(file) => {
                grant
                    .upload_quicken(file, &request.to_string(), commit)
                    .await
            }
            Self::Text { kind, content } => {
                request["content"] = json!(content);
                let suffix = if commit { "" } else { "/preview" };
                grant
                    .send_json(
                        reqwest::Method::POST,
                        &format!("/import/{kind}{suffix}"),
                        Some(&request),
                    )
                    .await
            }
        }
    }
}
fn string(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}
fn array(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}
fn input(value: &str, w: &mut Window, cx: &mut Context<ImportPage>) -> Entity<InputState> {
    cx.new(|cx| {
        let mut i = InputState::new(w, cx);
        i.set_value(value.to_string(), w, cx);
        i
    })
}
fn choice(
    options: Vec<Opt>,
    selected: &str,
    w: &mut Window,
    cx: &mut Context<ImportPage>,
) -> Choice {
    Choice::new(options, selected, true, w, cx, |_, _, _, cx| cx.notify())
}
struct Account {
    name: String,
    /// The preview's row for it (type, span, rows, the cutoff check).
    row: Value,
    target: Choice,
    create_name: Entity<InputState>,
    kind: Choice,
    cutoff: Entity<DateField>,
    old_action: Choice,
    old_days: Entity<InputState>,
    invert: bool,
    investment: bool,
}
struct Category {
    name: String,
    /// The preview's details for it (its lines and total).
    row: Value,
    target: Choice,
    custom: Entity<InputState>,
}
struct Symbol {
    name: String,
    symbol: Entity<InputState>,
    manual: bool,
}
#[derive(PartialEq, Eq, Clone, Copy)]
enum Stage {
    File,
    Map,
    Details,
    Review,
    Done,
}

pub struct ImportPage {
    state: Entity<AppState>,
    focus: FocusHandle,
    pasting: bool,
    paste: Entity<TextareaState>,
    stage: Stage,
    source: Option<Arc<Source>>,
    name: String,
    busy: bool,
    problem: Option<String>,
    dmy: bool,
    columns: Vec<(&'static str, Choice)>,
    headers: Vec<String>,
    request: Value,
    base: Value,
    answer: Value,
    accounts: Vec<Account>,
    categories: Vec<Category>,
    symbols: Vec<Symbol>,
    known_accounts: Vec<Value>,
    known_categories: Vec<Value>,
    initialize: bool,
    close_closed: bool,
    old_action: Choice,
    old_days: Entity<InputState>,
    file_problem: Option<words::Problem>,
    commit_error: Option<(&'static str, String)>,
    quicken_help: bool,
    filter: Entity<InputState>,
    needs_only: bool,
    show_closed: bool,
    focused: usize,
    list: FocusHandle,
    options_for: Option<usize>,
    sheet_focus: FocusHandle,
    sheet_return: Return,
    admin: bool,
    dropping: bool,
}
impl Focusable for ImportPage {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}
impl Page for ImportPage {
    fn route(&self) -> Route {
        Route::Import
    }
    fn anchor(&self, _: &Window, _: &App) -> Option<Anchor> {
        Some(Anchor::page(&Route::Import))
    }
    fn draws_header(&self) -> bool {
        true
    }
    fn hints(&self) -> &'static [crate::commands::CommandId] {
        if self.stage == Stage::Map {
            &[
                crate::commands::CommandId::SelectNext,
                crate::commands::CommandId::OpenItem,
            ]
        } else {
            &[]
        }
    }
    // No saved view: an import in progress holds the file itself, which a page opened again from
    // its route does not have. One step back keeps the page, and the import, as it was (L80).
}
impl ImportPage {
    pub fn new(state: Entity<AppState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self {
            state,
            focus: cx.focus_handle().tab_stop(true),
            pasting: false,
            paste: cx.new(|cx| TextareaState::new(window, cx).auto_grow(3, 8)),
            stage: Stage::File,
            source: None,
            name: String::new(),
            busy: false,
            problem: None,
            dmy: false,
            columns: vec![],
            headers: vec![],
            request: Value::Null,
            base: Value::Null,
            answer: Value::Null,
            accounts: vec![],
            categories: vec![],
            symbols: vec![],
            known_accounts: vec![],
            known_categories: vec![],
            initialize: false,
            close_closed: false,
            old_action: choice(old_options("Use the file"), "", window, cx),
            old_days: input("", window, cx),
            file_problem: None,
            commit_error: None,
            quicken_help: false,
            filter: cx.new(|cx| InputState::new(window, cx).placeholder("Filter accounts")),
            needs_only: false,
            show_closed: true,
            focused: 0,
            list: cx.focus_handle().tab_stop(true),
            options_for: None,
            sheet_focus: cx.focus_handle(),
            sheet_return: Return::default(),
            admin: false,
            dropping: false,
        }
    }
    fn reset(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        *self = Self::new(self.state.clone(), w, cx);
        cx.notify();
    }
    fn pick(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let prompt = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Choose a CSV, QIF or Quicken data file".into()),
        });
        self.busy = true;
        self.problem = None;
        cx.notify();
        cx.spawn(async move |weak, cx| {
            let selection = match prompt.await {
                Ok(Ok(Some(paths))) => paths.into_iter().next(),
                Ok(Ok(None)) => None,
                _ => {
                    weak.update(cx, |this, cx| {
                        this.busy = false;
                        this.problem = Some("Could not open the file chooser.".into());
                        cx.notify();
                    })
                    .ok();
                    return;
                }
            };
            weak.update(cx, |this, cx| {
                this.busy = false;
                if let Some(path) = selection {
                    this.open_path(path, cx);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
    /// Read a chosen or dropped file (off the UI thread) and take it as the source.
    fn open_path(&mut self, path: std::path::PathBuf, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.problem = None;
        self.file_problem = None;
        cx.notify();
        cx.spawn(async move |weak, cx| {
            let answer = cx
                .background_executor()
                .spawn(async move {
                    let name = path
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .to_string();
                    Source::read(&path).map(|source| (name, source))
                })
                .await;
            weak.update(cx, |this, cx| {
                this.busy = false;
                match answer {
                    Ok((name, source)) => this.selected(name, source, cx),
                    Err(e) => this.problem = Some(e),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
    fn selected(&mut self, name: String, source: Source, cx: &mut Context<Self>) {
        if self.stage != Stage::File {
            // A file dropped while one is being mapped: start again with it.
            self.stage = Stage::File;
            self.accounts.clear();
            self.categories.clear();
            self.symbols.clear();
        }
        self.file_problem = None;
        self.source = Some(Arc::new(source));
        self.name = name;
        self.pasting = false;
        self.columns.clear();
        self.headers.clear();
        self.problem = None;
        cx.notify();
    }
    fn initial(&mut self, cx: &mut Context<Self>) {
        let Some(source) = &self.source else { return };
        let mut req = match source.as_ref() {
            Source::Quicken(_) => json!({"investments":{}}),
            Source::Text { .. } => json!({"date_format":if self.dmy{"dmy"}else{"mdy"}}),
        };
        for (key, col) in &self.columns {
            let value = col.value(cx).unwrap_or_default();
            if !value.is_empty() {
                req["column_map"][*key] = json!(value);
            } else if matches!(*key, "date" | "amount" | "payee") {
                self.problem = Some(format!("Choose the {key} column."));
                cx.notify();
                return;
            }
        }
        self.transmit(req, false, cx);
    }
    fn transmit(&mut self, request: Value, commit: bool, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Some(source) = self.source.clone() else {
            return;
        };
        let Some(api) = self.state.read(cx).api.clone() else {
            self.problem = Some("Sign in to a Purser server to import.".into());
            cx.notify();
            return;
        };
        let initial = self.stage == Stage::File;
        let quicken = matches!(source.as_ref(), Source::Quicken(_));
        self.busy = true;
        self.problem = None;
        self.file_problem = None;
        self.commit_error = None;
        cx.notify();
        let sent = request.clone();
        let rx = crate::net::spawn(async move {
            let answer = source.send(&api, sent, commit).await?;
            let mut accounts = vec![];
            let mut categories = vec![];
            let mut admin = false;
            if initial {
                admin = api
                    .get_json::<Value>("/auth/me")
                    .await
                    .is_ok_and(|me| array(&me["scopes"]).iter().any(|s| s == "admin"));
                accounts = api
                    .get_list::<Value>("/accounts?include_hidden=true")
                    .await?;
                categories = api.get_list::<Value>("/categories").await?;
            }
            Ok::<_, NetError>((answer, accounts, categories, admin))
        });
        cx.spawn(async move |weak, cx| {
            let r = rx
                .recv()
                .await
                .unwrap_or_else(|e| Err(NetError::Other(e.to_string())));
            weak.update(cx, |this, cx| {
                this.busy = false;
                match r {
                    Ok((answer, accounts, categories, admin)) => {
                        if commit {
                            this.stage = Stage::Done;
                            this.source = None;
                            for path in [
                                "/accounts",
                                "/categories",
                                "/transactions",
                                "/attention/summary",
                            ] {
                                crate::reads::refresh(path, cx);
                            }
                        } else if initial {
                            this.known_accounts = accounts;
                            this.known_categories = categories;
                            this.admin = admin;
                            this.stage = Stage::Map;
                            this.base = answer.clone();
                            this.request = request;
                            if let Some(suggested) = answer["suggested_request"].as_object() {
                                for (k, v) in suggested {
                                    this.request[k] = v.clone();
                                }
                            }
                            this.initialize = true;
                        } else {
                            this.request = request;
                            this.stage = Stage::Review;
                            if array(&answer["investments"]["securities"]).iter().any(|s| {
                                s["needs_symbol"] == true
                                    && string(
                                        &this.request["investments"]["security_map"]
                                            [string(&s["security"])],
                                    )
                                    .trim()
                                    .is_empty()
                            }) {
                                this.problem = Some(
                                    "Enter the missing security symbols before importing.".into(),
                                );
                                this.stage = Stage::Details;
                            }
                        }
                        this.answer = answer;
                    }
                    Err(e) => {
                        this.state.update(cx, |s, cx| s.request_failed(&e, cx));
                        let layout = match &e {
                            NetError::Status(_, message) => {
                                serde_json::from_str::<Value>(message).ok().filter(|d| {
                                    d["detail"]["code"] == "csv_layout_unrecognized"
                                        || d["code"] == "csv_layout_unrecognized"
                                })
                            }
                            _ => None,
                        };
                        if commit {
                            this.commit_error = Some(words::commit_problem(&e));
                        } else if initial && let Some(detail) = layout {
                            let d = if detail["detail"].is_object() {
                                &detail["detail"]
                            } else {
                                &detail
                            };
                            this.headers = array(&d["columns"])
                                .iter()
                                .filter_map(|s| s.as_str().map(String::from))
                                .collect();
                            this.problem =
                                Some("Choose the matching columns in your CSV file.".into());
                        } else if initial {
                            this.file_problem = Some(words::file_problem(&e, quicken));
                        } else {
                            this.problem = Some(crate::kit::notice::error_sentence(&e).0);
                        }
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
    fn mapping(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.initialize = false;
        self.close_closed = self.request["close_closed"] == true;
        let old = &self.request["uncleared_older_than"];
        self.old_action = choice(old_options("Use the file"), string(&old["action"]), w, cx);
        self.old_days = input(&threshold(old), w, cx);
        for row in array(&self.base["accounts"]) {
            let name = string(&row["name"]);
            let investment = row["investment"] == true;
            let mut options = Opt::list(&[("skip", "Leave out"), ("create", "Create new")]);
            let suggested = &self.request["account_map"][name];
            for known in &self.known_accounts {
                if known["is_virtual"] == true
                    || (!known["closed_at"].is_null() && known["path"] != *suggested)
                    || (investment && known["type"] != "brokerage")
                {
                    continue;
                }
                // Its name, as the web lists your accounts; a closed one says so.
                let closed = if known["closed_at"].is_null() {
                    ""
                } else {
                    " (closed)"
                };
                options.push(Opt::new(
                    string(&known["path"]),
                    format!("{}{closed}", string(&known["name"])),
                ));
            }
            let initial = match suggested {
                Value::Null
                    if self.request["account_map"].get(name).is_none()
                        && (investment
                            || row["transfers_only"] == true
                            || row["transactions"] == 0) =>
                {
                    "skip"
                }
                Value::Null if self.request["account_map"].get(name).is_none() => "",
                Value::Null => "skip",
                Value::Object(_) => "create",
                other => string(other),
            };
            let create = &suggested["create"];
            let proposed =
                create["name"]
                    .as_str()
                    .unwrap_or(if name == "__default__" { "" } else { name });
            let kinds = if investment {
                "brokerage"
            } else {
                "checking savings cash credit_card loan brokerage property"
            };
            let kind = create["type"]
                .as_str()
                .or(row["suggested_type"].as_str())
                .or(row["type"].as_str())
                .unwrap_or("");
            let opts = &self.request["account_options"][name];
            let today = crate::bills::dates::today();
            let cutoff_day = opts["cutoff"]
                .as_str()
                .unwrap_or_else(|| string(&row["default_cutoff"]))
                .to_string();
            let cutoff = cx.new(|cx| {
                DateField::new(
                    "Import only before",
                    (!cutoff_day.is_empty()).then_some(cutoff_day.clone()),
                    &today,
                    w,
                    cx,
                )
            });
            self.accounts.push(Account {
                name: name.to_string(),
                row: row.clone(),
                target: choice(options, initial, w, cx),
                create_name: input(proposed, w, cx),
                kind: choice(
                    kinds
                        .split_whitespace()
                        .map(|k| Opt::new(k, crate::kit::values::humanize(k)))
                        .collect(),
                    if investment { "brokerage" } else { kind },
                    w,
                    cx,
                ),
                cutoff,
                old_action: choice(
                    old_options("Use the general rule"),
                    string(&opts["uncleared"]["action"]),
                    w,
                    cx,
                ),
                old_days: input(&threshold(&opts["uncleared"]), w, cx),
                invert: opts["invert"] == true,
                investment,
            });
        }
        for c in array(&self.base["category_details"]) {
            let name = string(&c["name"]);
            let mut options = Opt::list(&[
                ("own", "Use the file’s category"),
                ("none", "Uncategorized"),
                ("balance", "Balance only"),
                ("custom", "New category path"),
            ]);
            for known in &self.known_categories {
                let p = string(&known["path"]);
                if !p.is_empty() {
                    options.push(Opt::new(p, p.to_string()));
                }
            }
            let value = &self.request["category_map"][name];
            let selected = if array(&self.request["balance_only_categories"])
                .iter()
                .any(|v| v == name)
            {
                "balance"
            } else if self.request["category_map"].get(name).is_none() {
                "own"
            } else if value.is_null() {
                "none"
            } else if options.iter().any(|o| o.value == string(value)) {
                string(value)
            } else {
                "custom"
            };
            let custom = value
                .as_str()
                .unwrap_or_else(|| string(&c["suggested_path"]));
            self.categories.push(Category {
                name: name.to_string(),
                row: c.clone(),
                target: choice(options, selected, w, cx),
                custom: input(custom, w, cx),
            });
        }
        self.sync_symbols(w, cx);
    }
    fn sync_symbols(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let investments = &self.request["investments"];
        for security in array(&self.answer["investments"]["securities"]) {
            let name = string(&security["security"]);
            if name.is_empty() || self.symbols.iter().any(|s| s.name == name) {
                continue;
            }
            let value = string(&investments["security_map"][name]);
            self.symbols.push(Symbol {
                name: name.to_string(),
                symbol: input(value, w, cx),
                manual: array(&investments["skip_providers"])
                    .iter()
                    .any(|v| v == value),
            });
        }
    }
    fn account_mapping(&self, cx: &App) -> Result<(Value, bool), String> {
        let mut request = self.request.clone();
        let mut investing = false;
        request["account_options"] = json!({});
        for a in &self.accounts {
            let target = a.target.value(cx).unwrap_or_default();
            let name = a.name.as_str();
            if a.investment && target != "skip" {
                investing = true;
            }
            let mapped = match target.as_str() {
                "" => return Err(format!("Choose an account or leave out {name}.")),
                "skip" => Value::Null,
                "create" => {
                    let label = a.create_name.read(cx).value().trim().to_string();
                    let Some(kind) = a.kind.value(cx) else {
                        return Err(format!("Choose a type for {name}."));
                    };
                    if label.is_empty() {
                        return Err("Enter a name for the new account.".into());
                    }
                    let mut create = json!({"name":label,"type":kind});
                    if label == name
                        && let Some(path) = request["account_map"][name]["create"]["path"].as_str()
                    {
                        create["path"] = json!(path);
                    }
                    json!({"create":create})
                }
                _ => json!(target),
            };
            request["account_map"][name] = mapped;
            if !a.investment && target != "skip" {
                let cutoff = a
                    .cutoff
                    .read(cx)
                    .current(cx)
                    .map_err(|e| format!("{}: {e}", words::account_label(name)))?
                    .unwrap_or_default();
                request["account_options"][name]["uncleared"] = rule(
                    &a.old_action.value(cx).unwrap_or_default(),
                    &a.old_days.read(cx).value(),
                )?;
                request["account_options"][name]["invert"] = json!(a.invert);
                request["account_options"][name]["cutoff"] = if cutoff.is_empty() {
                    Value::Null
                } else {
                    json!(cutoff)
                };
            }
        }
        request["uncleared_older_than"] = rule(
            &self.old_action.value(cx).unwrap_or_default(),
            &self.old_days.read(cx).value(),
        )?;
        Ok((request, investing))
    }

    fn prepare(&self, cx: &App) -> Result<Value, String> {
        let (mut request, investing) = self.account_mapping(cx)?;
        request["balance_only_categories"] = json!([]);
        for c in &self.categories {
            let target = c.target.value(cx).unwrap_or_default();
            let name = c.name.as_str();
            if let Some(map) = request["category_map"].as_object_mut() {
                map.remove(name);
            }
            match target.as_str() {
                "own" => {}
                "none" => request["category_map"][name] = Value::Null,
                "balance" => request["balance_only_categories"]
                    .as_array_mut()
                    .unwrap()
                    .push(json!(name)),
                "custom" => {
                    let path = c.custom.read(cx).value().trim().to_string();
                    if path.is_empty() {
                        return Err(format!("Enter the new path for {name}."));
                    }
                    request["category_map"][name] = json!(path);
                }
                _ => request["category_map"][name] = json!(target),
            }
        }
        if matches!(self.source.as_deref(), Some(Source::Quicken(_))) {
            request["close_closed"] = json!(self.close_closed);
            if investing {
                let mut manual = vec![];
                request["investments"]["security_map"] = json!({});
                for security in &self.symbols {
                    let symbol = security.symbol.read(cx).value().trim().to_ascii_uppercase();
                    if !symbol.is_empty() {
                        request["investments"]["security_map"][&security.name] = json!(symbol);
                        if security.manual {
                            manual.push(symbol);
                        }
                    }
                }
                request["investments"]["skip_providers"] = json!(manual);
            } else {
                request["investments"] = Value::Null;
            }
        }
        Ok(request)
    }
}

fn old_options(default: &str) -> Vec<Opt> {
    Opt::list(&[
        ("", default),
        ("post", "Post"),
        ("leave_out", "Leave out"),
        ("expected", "Keep expected"),
    ])
}
fn threshold(old: &Value) -> String {
    old["days"]
        .as_u64()
        .map(|v| v.to_string())
        .unwrap_or_else(|| string(&old["before"]).to_string())
}
fn rule(action: &str, threshold: &str) -> Result<Value, String> {
    let t = threshold.trim();
    if action.is_empty() {
        return Ok(Value::Null);
    }
    if action == "expected" {
        return Ok(json!({"action":"expected"}));
    }
    if let Ok(days) = t.parse::<u32>() {
        return Ok(json!({"action":action,"days":days}));
    }
    if t == "cutoff" || (!t.is_empty() && crate::register::views::valid_day(t)) {
        return Ok(json!({"action":action,"before":t}));
    }
    Err("For older uncleared rows, enter whole days, a date such as 2026-12-24, or cutoff.".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn detects_files_and_pastes_without_converting_sqlite_to_text() {
        assert!(matches!(
            Source::parse("data", b"SQLite format 3\0\xff".to_vec()).unwrap(),
            Source::Quicken(_)
        ));
        assert!(matches!(
            Source::parse("", b" !Type:Bank\n".to_vec()).unwrap(),
            Source::Text { kind: "qif", .. }
        ));
        assert!(matches!(
            Source::parse("", b"date,amount,payee\n".to_vec()).unwrap(),
            Source::Text { kind: "csv", .. }
        ));
        assert!(Source::parse("", vec![]).is_err());
    }
    #[test]
    fn thresholds_are_dates_or_whole_days() {
        assert_eq!(
            rule("post", "2028-02-29").unwrap(),
            json!({"before":"2028-02-29","action":"post"})
        );
        assert!(rule("post", "2027-02-29").is_err());
        assert_eq!(
            rule("post", "14").unwrap(),
            json!({"days":14,"action":"post"})
        );
        assert_eq!(
            rule("expected", "14").unwrap(),
            json!({"action":"expected"})
        );
        assert!(rule("leave_out", "").is_err());
    }
    #[test]
    fn refuse_device_and_binary_uploads() {
        assert!(Source::read(std::path::Path::new("/dev/zero")).is_err());
        assert!(Source::parse("binary.csv", vec![0, 1, 2]).is_err());
    }
}
