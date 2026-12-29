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
    /// The amounts look reversed for the target's type: the flip says so.
    suspect: bool,
    /// The target the cutoff and the flip above were set for (null: none).
    set_for: Value,
    /// That target was only now picked, and the server has not yet said what it suggests for it.
    waiting: bool,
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
    /// The preview that says what the server suggests for targets just picked (purser#1700):
    /// on its way, its answer, and the request it refused (not sent again until a target changes).
    asking: bool,
    offered: Option<(Value, Result<Value, String>)>,
    refused: Option<Value>,
    /// Review was pressed while it was on its way: go on when it is in.
    review_next: bool,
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
            asking: false,
            offered: None,
            refused: None,
            review_next: false,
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
        self.asking = false;
        self.offered = None;
        self.refused = None;
        self.review_next = false;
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
                suspect: opts["invert"] == true || row["sign"]["suspect"] == true,
                set_for: Value::Null,
                waiting: false,
            });
        }
        // The starting request's own targets: its options are already theirs.
        for i in 0..self.accounts.len() {
            self.accounts[i].set_for = self.target_of(&self.accounts[i], cx).unwrap_or_default();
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
    /// Where a file account goes, as the request says it (null: left out).
    fn target_of(&self, a: &Account, cx: &App) -> Result<Value, String> {
        let name = a.name.as_str();
        let target = a.target.value(cx).unwrap_or_default();
        Ok(match target.as_str() {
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
                    && let Some(path) = self.request["account_map"][name]["create"]["path"].as_str()
                {
                    create["path"] = json!(path);
                }
                json!({"create":create})
            }
            _ => json!(target),
        })
    }

    /// A QIF or CSV account's cutoff and flip belong to the target they were set for. When the
    /// person picks another, they go, and the server is asked what it suggests for the new one
    /// (its bank feed's cutoff, a flip when the signs look reversed), which fills them in for the
    /// person to keep, change or clear (purser#1700). A Quicken file has its own cutoff choices.
    fn follow_targets(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.quicken() || !matches!(self.stage, Stage::Map | Stage::Details) {
            return;
        }
        if let Some((asked, answer)) = self.offered.take() {
            self.take_offer(asked, answer, w, cx);
        }
        for i in 0..self.accounts.len() {
            let now = self.target_of(&self.accounts[i], cx).unwrap_or_default();
            let a = &mut self.accounts[i];
            if a.set_for == now {
                continue;
            }
            a.waiting = !now.is_null();
            a.set_for = now;
            a.invert = false;
            a.suspect = false;
            a.cutoff.update(cx, |f, cx| f.set_quietly(None, w, cx));
            self.refused = None;
        }
        let picked: Vec<(&str, &Value)> = self
            .accounts
            .iter()
            .filter(|a| a.waiting)
            .map(|a| (a.name.as_str(), &a.set_for))
            .collect();
        if self.asking || picked.is_empty() {
            return;
        }
        let ask = asking(&self.request, &picked);
        if self.refused.as_ref() == Some(&ask) {
            return;
        }
        let (Some(source), Some(api)) = (self.source.clone(), self.state.read(cx).api.clone())
        else {
            return;
        };
        self.asking = true;
        let (sent, from) = (ask.clone(), source.clone());
        let rx = crate::net::spawn(async move { source.send(&api, sent, false).await });
        cx.spawn(async move |weak, cx| {
            let answer = rx
                .recv()
                .await
                .unwrap_or_else(|e| Err(NetError::Other(e.to_string())));
            weak.update(cx, |this, cx| {
                // The answer is about a file that is no longer the one being imported.
                if !this.source.as_ref().is_some_and(|s| Arc::ptr_eq(s, &from)) {
                    return;
                }
                this.asking = false;
                let answer = answer.map_err(|e| {
                    this.state.update(cx, |s, cx| s.request_failed(&e, cx));
                    crate::kit::notice::error_sentence(&e).0
                });
                this.offered = Some((ask, answer));
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Fill in what the server suggests for the targets it was asked about, where they are
    /// still the ones chosen; what the person entered meanwhile stays.
    fn take_offer(
        &mut self,
        asked: Value,
        answer: Result<Value, String>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let answer = match answer {
            Ok(answer) => answer,
            Err(problem) => {
                self.problem = Some(problem);
                self.refused = Some(asked);
                self.review_next = false;
                return;
            }
        };
        self.problem = None;
        for a in &mut self.accounts {
            if !a.waiting || asked["account_map"].get(&a.name) != Some(&a.set_for) {
                continue;
            }
            a.waiting = false;
            let offer = offer(&answer, &a.name);
            a.suspect = offer.suspect;
            a.invert |= offer.invert;
            if offer.cutoff.is_some() && a.cutoff.read(cx).current(cx) == Ok(None) {
                a.cutoff
                    .update(cx, |f, cx| f.set_quietly(offer.cutoff, w, cx));
            }
        }
    }

    /// Count the request. A target whose suggestion is not in yet waits for it, so nothing is
    /// counted without the cutoff the person has not been shown.
    fn review(&mut self, cx: &mut Context<Self>) {
        match self.prepare(cx) {
            Ok(_) if self.accounts.iter().any(|a| a.waiting) => {
                self.review_next = true;
                self.refused = None;
                self.problem = None;
                cx.notify();
            }
            Ok(request) => self.transmit(request, false, cx),
            Err(e) => {
                self.problem = Some(e);
                cx.notify();
            }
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
            let mapped = self.target_of(a, cx)?;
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

/// The preview that says what the server suggests for targets just picked: the request with those
/// accounts alone and no options, since the server suggests only what a request does not say.
fn asking(request: &Value, picked: &[(&str, &Value)]) -> Value {
    let mut ask = request.clone();
    ask["account_map"] = picked
        .iter()
        .map(|(name, target)| (name.to_string(), (*target).clone()))
        .collect::<serde_json::Map<_, _>>()
        .into();
    ask["account_options"] = json!({});
    ask
}

/// What a preview suggests for one file account.
#[derive(Debug, PartialEq, Eq)]
struct Offer {
    cutoff: Option<String>,
    invert: bool,
    suspect: bool,
}
fn offer(answer: &Value, name: &str) -> Offer {
    let option = &answer["suggested_request"]["account_options"][name];
    let invert = option["invert"] == true;
    Offer {
        cutoff: option["cutoff"].as_str().map(String::from),
        invert,
        suspect: invert
            || array(&answer["accounts"])
                .iter()
                .any(|a| a["name"] == name && a["sign"]["suspect"] == true),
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
    use gpui::{TestAppContext, VisualTestContext};
    use gpui_component::Root;
    use std::{cell::RefCell, rc::Rc};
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
    /// A bank CSV sent to an account picked by hand, as the server answers it (purser#1700).
    #[test]
    fn a_target_just_picked_is_asked_about_alone_and_without_options() {
        let request = json!({
            "date_format": "mdy",
            "account_map": {"Card": "liabilities.card"},
            "account_options": {"__default__": {"cutoff": "2026-01-02", "invert": false}},
        });
        assert_eq!(
            asking(&request, &[("__default__", &json!("assets.everyday"))]),
            json!({
                "date_format": "mdy",
                "account_map": {"__default__": "assets.everyday"},
                "account_options": {},
            })
        );
    }
    #[test]
    fn the_servers_suggestion_for_a_target_is_read_from_its_preview() {
        let answer = |cutoff: Value, invert: bool, suspect: bool| {
            json!({
                "accounts": [{"name": "__default__", "sign": {"suspect": suspect}}],
                "suggested_request": {"account_options": {
                    "__default__": {"cutoff": cutoff, "invert": invert, "uncleared": null}
                }},
            })
        };
        // A bank feed: its cutoff.
        assert_eq!(
            offer(&answer(json!("2026-03-03"), false, false), "__default__"),
            Offer {
                cutoff: Some("2026-03-03".into()),
                invert: false,
                suspect: false
            }
        );
        // A card whose export has spending as positive: the flip. For a card to create, only
        // the suggestion says so.
        for suspect in [true, false] {
            assert_eq!(
                offer(&answer(Value::Null, true, suspect), "__default__"),
                Offer {
                    cutoff: None,
                    invert: true,
                    suspect: true
                }
            );
        }
        // Nothing suggested.
        assert_eq!(
            offer(
                &json!({"accounts": [], "suggested_request": {"account_options": {}}}),
                "__default__"
            ),
            Offer {
                cutoff: None,
                invert: false,
                suspect: false
            }
        );
    }
    /// A bank CSV on the Accounts step: it names no account, and the household has a checking
    /// account with a bank feed and a card. No server is signed in, so a test answers for it.
    fn accounts_step(cx: &mut TestAppContext) -> (Entity<ImportPage>, &mut VisualTestContext) {
        cx.update(gpui_component::init);
        let slot: Rc<RefCell<Option<Entity<ImportPage>>>> = Rc::default();
        let capture = slot.clone();
        let (_, view) = cx.add_window_view(move |w, cx| {
            let config = crate::config::Config {
                synthetic: true,
                synthetic_rows: 10,
                memory_secrets: true,
                watch_desktop: false,
                ..Default::default()
            };
            let shell = crate::shell::build(config, w, cx);
            let state = shell.read(cx).state().clone();
            let page = cx.new(|cx| ImportPage::new(state, w, cx));
            page.update(cx, |p, _| {
                p.source = Some(Arc::new(Source::Text {
                    kind: "csv",
                    content: "Date,Payee,Amount".into(),
                }));
                p.stage = Stage::Map;
                p.known_accounts = vec![
                    json!({"path": "assets.second", "name": "Second", "type": "checking"}),
                    json!({"path": "liabilities.card", "name": "Card", "type": "credit_card"}),
                ];
                p.base = json!({
                    "accounts": [{"name": "__default__", "type": "checking", "transactions": 3,
                        "sign": {"suspect": false}}],
                    "category_details": [],
                });
                p.request = json!({"date_format": "mdy", "account_map": {}, "category_map": {},
                    "account_options": {}});
                p.initialize = true;
            });
            *capture.borrow_mut() = Some(page.clone());
            Root::new(page, w, cx)
        });
        view.run_until_parked();
        let page = slot.borrow().clone().unwrap();
        (page, view)
    }
    fn pick(page: &Entity<ImportPage>, view: &mut VisualTestContext, path: &str) {
        view.update(|w, cx| {
            page.update(cx, |p, cx| {
                p.accounts[0].target.show(path, w, cx);
                cx.notify();
            })
        });
        view.run_until_parked();
    }
    /// The server's answer about the target just picked.
    fn suggest(page: &Entity<ImportPage>, view: &mut VisualTestContext, option: Value) {
        page.update(view, |p, cx| {
            assert!(p.accounts[0].waiting, "the server is asked");
            let ask = asking(&p.request, &[("__default__", &p.accounts[0].set_for)]);
            p.offered = Some((
                ask,
                Ok(json!({"suggested_request": {"account_options": {"__default__": option}}})),
            ));
            cx.notify();
        });
        view.run_until_parked();
    }
    fn sent(page: &Entity<ImportPage>, view: &mut VisualTestContext) -> Value {
        page.read_with(view, |p, cx| {
            let options =
                p.account_mapping(cx).unwrap().0["account_options"]["__default__"].clone();
            json!([options["cutoff"], options["invert"]])
        })
    }
    #[gpui::test]
    fn a_target_picked_by_hand_brings_its_own_cutoff_and_flip(cx: &mut TestAppContext) {
        let (page, view) = accounts_step(cx);
        assert!(!page.read_with(view, |p, _| p.accounts[0].waiting));

        // An account with a bank feed: the server's cutoff.
        pick(&page, view, "assets.second");
        suggest(
            &page,
            view,
            json!({"cutoff": "2026-03-03", "invert": false}),
        );
        assert_eq!(sent(&page, view), json!(["2026-03-03", false]));

        // The person's own edit stays.
        view.update(|w, cx| {
            let field = page.read(cx).accounts[0].cutoff.clone();
            field.update(cx, |f, cx| f.set_quietly(None, w, cx));
            page.update(cx, |_, cx| cx.notify());
        });
        view.run_until_parked();
        assert_eq!(sent(&page, view), json!([null, false]));
        assert!(!page.read_with(view, |p, _| p.accounts[0].waiting));

        // Back to it by way of a card: the first one's cutoff goes with it, and the card's
        // reversed signs are offered flipped, in the card's words.
        pick(&page, view, "liabilities.card");
        suggest(&page, view, json!({"cutoff": null, "invert": true}));
        assert_eq!(sent(&page, view), json!([null, true]));
        page.read_with(view, |p, cx| {
            assert_eq!(
                p.option_words(&p.accounts[0], cx),
                ["Amounts look reversed for a credit card: their signs are flipped"]
            );
        });
        pick(&page, view, "assets.second");
        assert_eq!(sent(&page, view), json!([null, false]));
        suggest(
            &page,
            view,
            json!({"cutoff": "2026-03-03", "invert": false}),
        );
        assert_eq!(sent(&page, view), json!(["2026-03-03", false]));
    }
    /// What happens to the signs is said to its last word, on as many lines as the column needs.
    #[gpui::test]
    fn the_flip_is_said_whole_in_a_narrow_column(cx: &mut TestAppContext) {
        let (page, view) = accounts_step(cx);
        pick(&page, view, "liabilities.card");
        suggest(&page, view, json!({"cutoff": null, "invert": true}));
        let mut height = |width: f32| {
            view.simulate_resize(gpui::size(gpui::px(width), gpui::px(900.)));
            view.run_until_parked();
            view.debug_bounds("account-words-0-0")
                .expect("the sentence")
                .size
                .height
        };
        let line = height(2000.);
        assert!(height(800.) >= line * 2., "it goes on to a second line");
    }
    #[gpui::test]
    fn review_waits_for_the_suggestion(cx: &mut TestAppContext) {
        let (page, view) = accounts_step(cx);
        pick(&page, view, "assets.second");
        page.update(view, |p, cx| p.review(cx));
        view.run_until_parked();
        page.read_with(view, |p, _| assert!(p.review_next && !p.busy));
        suggest(
            &page,
            view,
            json!({"cutoff": "2026-03-03", "invert": false}),
        );
        // It went on by itself; with no server signed in, that is as far as it gets.
        page.read_with(view, |p, _| {
            assert!(!p.review_next);
            assert_eq!(
                p.problem.as_deref(),
                Some("Sign in to a Purser server to import.")
            );
        });
    }
    #[test]
    fn refuse_device_and_binary_uploads() {
        assert!(Source::read(std::path::Path::new("/dev/zero")).is_err());
        assert!(Source::parse("binary.csv", vec![0, 1, 2]).is_err());
    }
}
