//! Import lots in the side sheet, as the web's `components/LotImportDialog.tsx` (#625, #1324):
//! a broker's lot file for one account. The app reads the file and sends its text; the server
//! reads it, plans the capture and answers with what it would change, which the sheet counts
//! per holding. Columns the server cannot find are chosen from the file's own headers, a file
//! of one holding is given its symbol, and the mapping is remembered per account on this
//! computer (the web keeps it in the browser). A commit sends the preview's plan hash.
use super::render::*;
use super::*;
use crate::kit::date_field::{DateField, DateFieldEvent};
use crate::kit::field::{Choice, Field as FieldBox, Opt, tag};
use crate::kit::notice::Notice;
use crate::kit::sheet::Sheet;
use crate::kit::table::{Column, Row, Table};
use crate::kit::values as v;
use crate::pages::bills::widgets::{note, text_input};
use crate::ui::{self, PressExt as _};
use gpui::{AnyElement, IntoElement, ParentElement as _, SharedString, Styled as _, div, rems};
use gpui_component::checkbox::Checkbox;
use std::collections::BTreeMap;

/// The file's fields, in the server's names and the web's words (`core/lot_csv.FIELDS`).
pub(super) const FIELDS: [(&str, &str); 12] = [
    ("symbol", "Symbol"),
    ("acquired_on", "Acquired"),
    ("quantity", "Shares"),
    ("cost_basis", "Total cost"),
    ("basis_per_share", "Cost per share"),
    ("sold_on", "Sold"),
    ("proceeds", "Proceeds"),
    ("term", "Term"),
    ("wash_sale_adjustment", "Wash sale"),
    ("external_ref", "Lot ID"),
    ("plan", "Plan"),
    ("acquisition", "Acquisition"),
];

const DATE_ORDERS: [(&str, &str); 3] = [
    ("detect", "Detect"),
    ("mdy", "MM/DD/YYYY"),
    ("dmy", "DD/MM/YYYY"),
];

/// The server's cap on a file's text (`LotImportBody.content`).
const MAX_CHARACTERS: usize = 5_000_000;

/// The file where each account's last column mapping is kept.
const MAPPING_FILE: &str = "lot-import.json";

/// What went wrong with the file, as the web sorts it.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Problem {
    /// The server could not find some columns: choose them from the file's.
    Columns,
    /// The file does not say the order of its slashed dates.
    Dates,
    Message {
        heading: Option<String>,
        message: String,
    },
}

/// The file's columns as the server read them (`columns_not_found`).
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct FileColumns {
    pub missing: Vec<String>,
    pub columns: Vec<String>,
    pub detected: BTreeMap<String, String>,
}

pub(super) struct Import {
    file_name: Option<String>,
    content: String,
    date_order: &'static str,
    as_of: Entity<DateField>,
    partial: bool,
    column_map: Option<BTreeMap<String, String>>,
    symbol: String,
    busy: bool,
    preview: Option<Value>,
    problem: Option<Problem>,
    columns: Option<FileColumns>,
    mapping: bool,
    selects: BTreeMap<&'static str, Choice>,
    one_symbol: Entity<InputState>,
    notice: Option<String>,
    done: Option<Value>,
    /// Only the latest request's answer is shown.
    latest: u64,
}

/// The import's request body (the web's `body`).
pub(super) fn request_body(
    content: &str,
    date_order: &str,
    as_of: Option<&str>,
    partial: bool,
    column_map: Option<&BTreeMap<String, String>>,
    symbol: &str,
) -> Value {
    let mut body = json!({"content": content, "basis_policy": "keep"});
    if date_order != "detect" {
        body["date_format"] = json!(date_order);
    }
    if let Some(day) = as_of.filter(|d| !d.is_empty()) {
        body["as_of"] = json!(day);
    }
    if partial {
        body["completeness"] = json!("partial");
    }
    if let Some(map) = column_map.filter(|m| !m.is_empty()) {
        body["column_map"] = json!(map);
    }
    if !symbol.is_empty() {
        body["symbol"] = json!(symbol);
    }
    body
}

/// A refusal's `detail` (the web's `problemOf`).
pub(super) fn problem_of(detail: &Value, fallback: &str) -> (Problem, Option<FileColumns>) {
    let code = detail["code"].as_str().unwrap_or_default();
    let strings = |v: &Value| {
        v.as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|s| s.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default()
    };
    match code {
        "columns_not_found" => {
            let detected = detail["detected"]
                .as_object()
                .map(|m| {
                    m.iter()
                        .filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_owned())))
                        .collect()
                })
                .unwrap_or_default();
            let columns = FileColumns {
                missing: strings(&detail["missing"]),
                columns: strings(&detail["columns"]),
                detected,
            };
            (Problem::Columns, Some(columns))
        }
        "date_order_unknown" => (Problem::Dates, None),
        "unreadable_file" if detail["row"].is_u64() => {
            let row = detail["row"].as_u64().unwrap_or_default();
            let message = detail["message"].as_str().unwrap_or_default();
            // The message starts with where; the heading says it once.
            let message = match message.split_once(": ") {
                Some((place, rest)) if place.starts_with("row ") => rest.to_string(),
                _ => message.to_string(),
            };
            let heading = match detail["column"].as_str() {
                Some(c) => format!("Row {row}, {c}"),
                None => format!("Row {row}"),
            };
            (
                Problem::Message {
                    heading: Some(heading),
                    message,
                },
                None,
            )
        }
        _ => (
            Problem::Message {
                heading: None,
                message: detail["message"].as_str().unwrap_or(fallback).to_string(),
            },
            None,
        ),
    }
}

/// How many of a holding's changes are of these kinds.
fn count(plan: &Value, kinds: &[&str]) -> usize {
    rows(&plan["changes"])
        .iter()
        .filter(|c| kinds.contains(&text(c, "kind")))
        .count()
}
const ADDED: &[&str] = &["new_lot"];
const CLOSED: &[&str] = &["closed_lot", "closed_record"];
const UPDATED: &[&str] = &["fill_basis", "replace_basis", "assign_ref", "assign_plan"];

/// "Symbol, Acquired and Shares".
fn listed(fields: &[String]) -> String {
    let names: Vec<&str> = fields
        .iter()
        .map(|f| {
            FIELDS
                .iter()
                .find(|(k, _)| k == f)
                .map_or(f.as_str(), |(_, l)| l)
        })
        .collect();
    match names.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
        _ => names.join(""),
    }
}

/// The remembered mappings, by account.
fn remembered(dir: Option<&std::path::Path>) -> BTreeMap<String, BTreeMap<String, String>> {
    dir.and_then(|d| std::fs::read(d.join(MAPPING_FILE)).ok())
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

impl InvestmentsPage {
    /// The account and the holding an import is for: the Tax view's row, else the page's.
    fn import_target(&self) -> Option<(String, Option<String>)> {
        if let Some(d) = &self.lot_destination {
            return Some((d.account_id.clone(), Some(d.symbol.clone())));
        }
        Some((
            account(&self.route)?.to_owned(),
            symbol(&self.route).map(str::to_owned),
        ))
    }

    pub(super) fn open_import(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let today = self.today.clone();
        let as_of = cx.new(|cx| {
            let mut d = DateField::new("As of", Some(today.clone()), &today, window, cx);
            if !today.is_empty() {
                d.bounds(None, Some(today.clone()), window, cx);
            }
            d
        });
        cx.subscribe(&as_of, |p, _, _: &DateFieldEvent, cx| p.import_again(cx))
            .detach();
        let one_symbol = cx.new(|cx| InputState::new(window, cx).placeholder("EXCO"));
        self.import = Some(Import {
            file_name: None,
            content: String::new(),
            date_order: "detect",
            as_of,
            partial: false,
            column_map: None,
            symbol: String::new(),
            busy: false,
            preview: None,
            problem: None,
            columns: None,
            mapping: false,
            selects: BTreeMap::new(),
            one_symbol,
            notice: None,
            done: None,
            latest: 0,
        });
        window.focus(&self.sheet_focus, cx);
        cx.notify();
    }

    pub(super) fn close_import(&mut self) {
        self.import = None;
        self.lot_destination = None;
    }

    /// Choose the file with the desktop's file chooser.
    fn choose_file(&mut self, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Import lots".into()),
        });
        cx.spawn(async move |this, cx| {
            let result = match picked.await {
                Ok(Ok(Some(paths))) => {
                    cx.background_executor()
                        .spawn(async move {
                            use std::io::Read;
                            let path = paths.first().ok_or("Choose a CSV file.")?;
                            let name = path
                                .file_name()
                                .map(|n| n.to_string_lossy().to_string())
                                .unwrap_or_default();
                            let mut content = String::new();
                            std::fs::File::open(path)
                                .map_err(|e| e.to_string())?
                                .take(MAX_CHARACTERS as u64 + 1)
                                .read_to_string(&mut content)
                                .map_err(|_| {
                                    "This file is not a CSV file Purser can read.".to_string()
                                })?;
                            Ok(Some((name, content)))
                        })
                        .await
                }
                Ok(Ok(None)) => Ok(None),
                Ok(Err(e)) => Err(e.to_string()),
                Err(e) => Err(e.to_string()),
            };
            this.update(cx, |p, cx| {
                p.file_chosen(result, cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn file_chosen(
        &mut self,
        result: Result<Option<(String, String)>, String>,
        cx: &mut Context<Self>,
    ) {
        let Some(import) = &mut self.import else {
            return;
        };
        let (name, content) = match result {
            Ok(Some(f)) => f,
            Ok(None) => return,
            Err(e) => {
                import.problem = Some(Problem::Message {
                    heading: None,
                    message: e,
                });
                return;
            }
        };
        import.latest += 1;
        import.notice = None;
        import.done = None;
        import.columns = None;
        import.mapping = false;
        import.preview = None;
        import.file_name = Some(name);
        if content.len() > MAX_CHARACTERS {
            import.content.clear();
            import.problem = Some(Problem::Message {
                heading: None,
                message: "This file is too large to import at once. Split it by symbol.".into(),
            });
            return;
        }
        import.content = content;
        import.column_map = None;
        import.symbol.clear();
        self.import_run(false, false, cx);
    }

    /// An option changed: read the file again with it.
    fn import_again(&mut self, cx: &mut Context<Self>) {
        if self.import.as_ref().is_some_and(|i| !i.content.is_empty()) {
            self.import_run(false, false, cx);
        }
    }

    /// Preview (`commit` false) or import, the latest request winning.
    fn import_run(&mut self, commit: bool, skip: bool, cx: &mut Context<Self>) {
        let Some((account_id, _)) = self.import_target() else {
            return;
        };
        let Some(api) = self.state.read(cx).api.clone() else {
            if let Some(i) = &mut self.import {
                i.problem = Some(Problem::Message {
                    heading: None,
                    message: "Sign in to a Purser server to import.".into(),
                });
            }
            return;
        };
        let Some(import) = &mut self.import else {
            return;
        };
        import.latest += 1;
        let asked = import.latest;
        import.busy = true;
        import.problem = None;
        if !commit {
            import.preview = None;
        }
        let as_of = import.as_of.read(cx).value().map(str::to_owned);
        let as_of = as_of.filter(|d| *d != self.today);
        let mut body = request_body(
            &import.content,
            import.date_order,
            as_of.as_deref(),
            import.partial,
            import.column_map.as_ref(),
            &import.symbol,
        );
        body["dry_run"] = json!(!commit);
        body["skip_conflicts"] = json!(skip);
        if commit {
            let Some(hash) = import
                .preview
                .as_ref()
                .and_then(|p| p["plan_hash"].as_str())
            else {
                import.busy = false;
                return;
            };
            body["expect_hash"] = json!(hash);
        }
        let path = format!("/accounts/{}/lot-imports", segment(&account_id));
        let rx =
            crate::net::spawn(async move { api.send_json(Method::POST, &path, Some(&body)).await });
        cx.spawn(async move |this, cx| {
            let answer = rx
                .recv()
                .await
                .unwrap_or_else(|e| Err(crate::net::NetError::Other(e.to_string())));
            this.update(cx, |p, cx| {
                p.import_answered(asked, commit, account_id, answer, cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn import_answered(
        &mut self,
        asked: u64,
        commit: bool,
        account_id: String,
        answer: Result<Value, crate::net::NetError>,
        cx: &mut Context<Self>,
    ) {
        let dir = self.state.read(cx).config.config_dir.clone();
        let Some(import) = &mut self.import else {
            return;
        };
        if asked != import.latest {
            return;
        }
        import.busy = false;
        match answer {
            Ok(v) if commit => {
                import.done = Some(v);
                crate::reads::refresh("/accounts", cx);
                self.load(cx);
            }
            Ok(v) => {
                import.mapping = false;
                import.preview = Some(v);
                if let (Some(map), Some(dir)) = (&import.column_map, dir) {
                    let mut all = remembered(Some(&dir));
                    all.insert(account_id, map.clone());
                    // Best effort: the mapping lasts for this visit when the file cannot be written.
                    let _ = std::fs::create_dir_all(&dir).and_then(|_| {
                        std::fs::write(
                            dir.join(MAPPING_FILE),
                            serde_json::to_vec(&all).unwrap_or_default(),
                        )
                    });
                }
            }
            Err(e) => {
                let detail = match &e {
                    crate::net::NetError::Status(_, body) => serde_json::from_str::<Value>(body)
                        .map(|b| b["detail"].clone())
                        .unwrap_or(Value::Null),
                    _ => Value::Null,
                };
                if commit && detail["code"] == "preview_stale" {
                    import.notice = Some("Changed since the preview. Check it again.".into());
                    self.import_run(false, false, cx);
                    return;
                }
                let (sentence, _) = crate::kit::notice::error_sentence(&e);
                let (problem, columns) = problem_of(&detail, &sentence);
                if let Some(columns) = columns {
                    import.columns = Some(columns);
                    import.mapping = true;
                    import.selects.clear();
                }
                import.problem = Some(problem);
            }
        }
    }

    /// Before drawing: the column choices list the file's own headers.
    pub(super) fn sync_import(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let dir = self.state.read(cx).config.config_dir.clone();
        let (account_id, offered) = self.import_target().unwrap_or_default();
        let Some(import) = &mut self.import else {
            return;
        };
        if !import.mapping || !import.selects.is_empty() {
            return;
        }
        // The holding the sheet was opened from is the symbol offered for a file without one.
        if let Some(sym) = offered
            && import.one_symbol.read(cx).value().is_empty()
        {
            import
                .one_symbol
                .update(cx, |s, cx| s.set_value(sym, window, cx));
        }
        let Some(file) = import.columns.clone() else {
            return;
        };
        let mut options = vec![Opt::new("", "—")];
        for c in &file.columns {
            if !options.iter().any(|o| &o.value == c) {
                options.push(Opt::new(c.clone(), c.clone()));
            }
        }
        // The account's last map for what the server did not find, then what it found, then
        // this file's own map (the web's order).
        let usable = |map: &BTreeMap<String, String>| -> BTreeMap<String, String> {
            map.iter()
                .filter(|(_, c)| file.columns.contains(c))
                .map(|(k, c)| (k.clone(), c.clone()))
                .collect()
        };
        let mut chosen = remembered(dir.as_deref())
            .get(&account_id)
            .map(usable)
            .unwrap_or_default();
        chosen.extend(file.detected.clone());
        if let Some(map) = &import.column_map {
            chosen.extend(usable(map));
        }
        for (key, _) in FIELDS {
            let value = chosen.get(key).cloned().unwrap_or_default();
            let choice = Choice::new(options.clone(), &value, false, window, cx, |_, _, _, cx| {
                cx.notify()
            });
            if let Some(i) = &mut self.import {
                i.selects.insert(key, choice);
            }
        }
    }

    fn apply_columns(&mut self, cx: &mut Context<Self>) {
        let Some(import) = &mut self.import else {
            return;
        };
        let Some(file) = import.columns.clone() else {
            return;
        };
        let mut map = BTreeMap::new();
        let mut has_symbol = false;
        for (key, choice) in &import.selects {
            let column = choice.value(cx).unwrap_or_default();
            if *key == "symbol" && !column.is_empty() {
                has_symbol = true;
            }
            if !column.is_empty() && file.detected.get(*key) != Some(&column) {
                map.insert(key.to_string(), column);
            }
        }
        let one = import.one_symbol.read(cx).value().trim().to_uppercase();
        import.column_map = Some(map);
        import.symbol = if has_symbol { String::new() } else { one };
        self.import_run(false, false, cx);
    }

    /// The import's sheet.
    pub(super) fn import_sheet(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let import = self.import.as_ref()?;
        let account_name = match &self.lot_destination {
            Some(d) => d.account_name.clone(),
            None => self.account_name(cx),
        };
        let mut sheet = Sheet::new("lot-import", "Import lots")
            .context(account_name)
            .focus(&self.sheet_focus)
            .scroll(&self.sheet_scroll);
        if let Some(done) = &import.done {
            let closed: usize = rows(&done["symbols"])
                .iter()
                .filter(|s| {
                    !rows(&done["skipped_symbols"])
                        .iter()
                        .any(|k| k == &s["symbol"])
                })
                .map(|s| count(s, CLOSED))
                .sum();
            let created = rows(&done["created_lots"]).len() as i64;
            let mut words = if done["retry"] == true {
                format!(
                    "Imported before, as of {}. Nothing changed.",
                    v::date(text(done, "as_of"))
                )
            } else {
                format!(
                    "Imported: {}{}, as of {}.",
                    v::plural(created, "new lot", "new lots"),
                    if closed > 0 {
                        format!(
                            " and {}",
                            v::plural(closed as i64, "closed lot", "closed lots")
                        )
                    } else {
                        String::new()
                    },
                    v::date(text(done, "as_of"))
                )
            };
            let skipped: Vec<&str> = rows(&done["skipped_symbols"])
                .iter()
                .filter_map(Value::as_str)
                .collect();
            if !skipped.is_empty() {
                words.push_str(&format!(" Skipped {}.", skipped.join(", ")));
            }
            return Some(
                sheet
                    .child(Notice::success("lot-import-done", words))
                    .cancel_label("Done")
                    .on_cancel(ui::pressed(cx, |p, w, cx| p.close_sheet(w, cx)))
                    .over_page()
                    .render(cx)
                    .into_any_element(),
            );
        }
        // The file.
        let file_words = import
            .file_name
            .clone()
            .unwrap_or_else(|| "No file chosen".into());
        sheet = sheet.child(
            FieldBox::new("lot-import-file", "File")
                .help("A CSV file of your broker's lots.")
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(tag(
                            "lot-import-choose",
                            crate::kit::controls::button(
                                "lot-import-choose",
                                if import.file_name.is_some() {
                                    "Choose another file…"
                                } else {
                                    "Choose file…"
                                },
                                crate::kit::controls::Kind::Standard,
                            )
                            .on_press(ui::pressed(cx, |p, _, cx| p.choose_file(cx))),
                        ))
                        .child(div().id("lot-import-file-name").child(file_words)),
                ),
        );
        let order = import.date_order;
        sheet = sheet
            .child(FieldBox::new("lot-import-dates", "Dates").child(
                crate::kit::controls::segmented(
                    "lot-import-dates",
                    &DATE_ORDERS,
                    order,
                    crate::kit::controls::chosen(cx, |p: &mut Self, value: &'static str, _, cx| {
                        if let Some(i) = &mut p.import {
                            i.date_order = value;
                        }
                        p.import_again(cx);
                        cx.notify();
                    }),
                ),
            ))
            .child(FieldBox::new("lot-import-as-of", "As of").child(import.as_of.clone()))
            .child(tag(
                "lot-import-partial",
                Checkbox::new("lot-import-partial")
                    .label("Some lots only")
                    .checked(import.partial)
                    .tab_stop(true)
                    .on_press(ui::pressed(cx, |p, _, cx| {
                        if let Some(i) = &mut p.import {
                            i.partial = !i.partial;
                        }
                        p.import_again(cx);
                        cx.notify();
                    })),
            ));
        // Where the read stands.
        let status = if import.busy {
            Some("Reading…".to_string())
        } else {
            import.preview.as_ref().map(|p| {
                if p["retry"] == true {
                    format!(
                        "Imported before, as of {}. Nothing to change.",
                        v::date(text(p, "as_of"))
                    )
                } else {
                    format!("Lots as of {}", v::date(text(p, "as_of")))
                }
            })
        };
        if let Some(s) = status {
            sheet = sheet.child(Notice::info("lot-import-status", s));
        }
        if let Some(n) = &import.notice {
            sheet = sheet.child(Notice::warning("lot-import-notice", n.clone()));
        }
        match &import.problem {
            Some(Problem::Dates) => {
                sheet = sheet.child(Notice::error(
                    "lot-import-problem",
                    "Pick the date order: MM/DD or DD/MM.",
                ))
            }
            Some(Problem::Message { heading, message }) => {
                let words = match heading {
                    Some(h) => format!("{h}: {message}"),
                    None => message.clone(),
                };
                sheet = sheet.child(Notice::error("lot-import-problem", words));
            }
            _ => {}
        }
        // The columns to choose.
        if import.mapping
            && let Some(file) = &import.columns
        {
            let symbol_only = import.column_map.is_none() && file.missing == ["symbol"];
            let mut group = div().id("lot-import-columns").flex().flex_col().gap_2();
            if symbol_only {
                group = group.child(
                    FieldBox::new("lot-import-one", "Symbol")
                        .help("No symbol column.")
                        .child(text_input(
                            "lot-import-one-input",
                            "Symbol",
                            &import.one_symbol,
                        )),
                );
            } else {
                let asked: Vec<String> = file.missing.clone();
                group = group.child(
                    div()
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .child(format!("Choose the columns for {}.", listed(&asked))),
                );
                let mut grid = div().flex().flex_wrap().gap_3();
                for (key, label) in FIELDS {
                    if let Some(choice) = import.selects.get(key) {
                        grid = grid.child(div().w(rems(11.)).child(
                            FieldBox::new(format!("lot-import-col-{key}"), label).child(
                                choice.element(format!("lot-import-select-{key}"), label, false),
                            ),
                        ));
                    }
                }
                let symbol_chosen = import
                    .selects
                    .get("symbol")
                    .and_then(|c| c.value(cx))
                    .is_some_and(|c| !c.is_empty());
                if !symbol_chosen {
                    grid = grid.child(div().w(rems(11.)).child(
                        FieldBox::new("lot-import-one", "One symbol").child(text_input(
                            "lot-import-one-input",
                            "One symbol",
                            &import.one_symbol,
                        )),
                    ));
                }
                group = group.child(grid);
            }
            group = group.child(tag(
                "lot-import-apply",
                crate::kit::controls::button(
                    "lot-import-apply",
                    "Preview",
                    crate::kit::controls::Kind::Standard,
                )
                .on_press(ui::pressed(cx, |p, _, cx| p.apply_columns(cx))),
            ));
            sheet = sheet.child(group);
        }
        // The preview, counted.
        let mut can_import = false;
        let mut skip = false;
        if let Some(preview) = &import.preview
            && preview["retry"] != true
        {
            let symbols = rows(&preview["symbols"]);
            let refused: Vec<&Value> = symbols
                .iter()
                .filter(|s| !rows(&s["conflicts"]).is_empty())
                .collect();
            let clean = symbols.len() - refused.len();
            can_import = refused.is_empty() || clean > 0;
            skip = !refused.is_empty();
            let columns = vec![
                Column::fill("holding", "Holding"),
                Column::number("added", "Added", rems(4.5)),
                Column::number("closed", "Closed", rems(4.5)),
                Column::number("updated", "Updated", rems(4.5)),
                Column::number("unchanged", "Unchanged", rems(5.5)),
                Column::number("refused", "Refused", rems(4.5)),
            ];
            let list = symbols
                .iter()
                .enumerate()
                .map(|(ix, s)| {
                    let (a, c, u) = (count(s, ADDED), count(s, CLOSED), count(s, UPDATED));
                    let r = rows(&s["conflicts"]).len();
                    Row::item(
                        format!("plan-{ix}"),
                        format!(
                            "{}: {a} added, {c} closed, {u} updated, {r} refused",
                            text(s, "symbol")
                        ),
                    )
                    .cell(text(s, "symbol").to_string())
                    .cell(a.to_string())
                    .cell(c.to_string())
                    .cell(u.to_string())
                    .cell(s["unchanged"].as_u64().unwrap_or_default().to_string())
                    .cell(if r > 0 {
                        words::toned(r.to_string(), Some("-1"), cx)
                    } else {
                        div().child("0").into_any_element()
                    })
                })
                .collect();
            sheet = sheet.child(
                Table::new("lot-import-preview", "Preview", columns)
                    .rows(list)
                    .end_width(rems(0.))
                    .render(window, cx),
            );
            for s in symbols {
                for c in rows(&s["changes"]) {
                    if c["kind"] == "recount" && c["quantity"].is_string() {
                        sheet = sheet.child(div().text_sm().child(format!(
                            "{}: shares set to {}",
                            text(s, "symbol"),
                            words::shares(&c["quantity"])
                        )));
                    }
                }
                if s["stale"] == true {
                    sheet = sheet.child(
                        note(
                            format!(
                                "{}: open lots older than the capture of {}, not applied.",
                                text(s, "symbol"),
                                v::date(text(s, "latest_capture_as_of"))
                            ),
                            cx,
                        )
                        .text_xs(),
                    );
                }
            }
            if !preview["repeat_of"].is_null() {
                sheet = sheet.child(note("Same lots as before.", cx).text_xs());
            }
            for s in &refused {
                for c in rows(&s["conflicts"]) {
                    let why = c["message"]
                        .as_str()
                        .or(c["kind"].as_str())
                        .unwrap_or_default();
                    sheet = sheet.child(words::toned(
                        format!("{}: {why}", text(s, "symbol")),
                        Some("-1"),
                        cx,
                    ));
                }
            }
            if import.column_map.is_some() && import.columns.is_some() && !import.mapping {
                sheet = sheet.child(tag(
                    "lot-import-change-columns",
                    crate::kit::controls::button(
                        "lot-import-change-columns",
                        "Change columns",
                        crate::kit::controls::Kind::Standard,
                    )
                    .on_press(ui::pressed(cx, |p, _, cx| {
                        if let Some(i) = &mut p.import {
                            i.mapping = true;
                            i.selects.clear();
                        }
                        cx.notify();
                    })),
                ));
            }
        }
        let label: SharedString = if skip {
            "Import the rest".into()
        } else {
            "Import".into()
        };
        Some(
            sheet
                .save(label, can_import, import.busy)
                .on_save(ui::pressed(cx, move |p, _, cx| {
                    let ready = p
                        .import
                        .as_ref()
                        .is_some_and(|i| !i.busy && i.preview.is_some());
                    if ready {
                        p.import_run(true, skip, cx);
                    }
                }))
                .on_cancel(ui::pressed(cx, |p, w, cx| p.close_sheet(w, cx)))
                .over_page()
                .render(cx)
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_request_names_only_what_the_person_chose() {
        let mut map = BTreeMap::new();
        map.insert("quantity".to_string(), "Qty".to_string());
        assert_eq!(
            request_body("a,b", "detect", None, false, None, ""),
            json!({"content":"a,b","basis_policy":"keep"})
        );
        assert_eq!(
            request_body("a,b", "dmy", Some("2026-12-01"), true, Some(&map), "EXCO"),
            json!({"content":"a,b","basis_policy":"keep","date_format":"dmy","as_of":"2026-12-01",
                   "completeness":"partial","column_map":{"quantity":"Qty"},"symbol":"EXCO"})
        );
    }

    #[test]
    fn a_refusal_names_the_columns_the_file_has() {
        let detail = json!({"code":"columns_not_found","missing":["acquired_on"],
            "columns":["Ticker","Date bought","Qty"],"detected":{"symbol":"Ticker"}});
        let (problem, columns) = problem_of(&detail, "");
        assert_eq!(problem, Problem::Columns);
        let columns = columns.unwrap();
        assert_eq!(columns.columns, ["Ticker", "Date bought", "Qty"]);
        assert_eq!(columns.detected["symbol"], "Ticker");
        assert_eq!(
            listed(&["symbol".into(), "acquired_on".into(), "quantity".into()]),
            "Symbol, Acquired and Shares"
        );
        let (problem, _) = problem_of(
            &json!({"code":"unreadable_file","row":4,"column":"Qty","message":"row 4, column 'Qty': not a number"}),
            "",
        );
        assert_eq!(
            problem,
            Problem::Message {
                heading: Some("Row 4, Qty".into()),
                message: "not a number".into()
            }
        );
    }
}
