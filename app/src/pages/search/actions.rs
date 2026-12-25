//! The selection and its group action (findings T5, T6). Shift-click, Ctrl-click, Shift+J and
//! Shift+K select rows (Space too); a bar above the list then says how many are selected and
//! offers Change category… (the batch, previewed before it applies, in the side sheet), Inspect
//! or ask the agent (the Selected transactions page, 50 at a time), Copy and Clear selection.
//! A row's own actions are in its menu (`host`), never in this bar.
//!
//! Selection is ordered by immutable IDs. Filtering resets it, paging and live reordering do
//! not. Batch previews and writes go through the same API.
use super::*;
use crate::kit::controls::{self, Kind};
use crate::kit::field::Field;
use crate::kit::sheet::Sheet;
use crate::totals::Picked;
use crate::ui::PressExt as _;
use crate::{
    pages::editor::CategoryPicker,
    register::{category::Offer, forms::Request},
};
use serde_json::{Value, json};

const SELECTION_LIMIT: usize = 50;
const CATEGORY_LIMIT: usize = 500;

#[derive(Default)]
pub(super) struct Actions {
    pub marked: Vec<(String, String)>,
    /// Select All: every row the filters match, but these ids. `marked` is then empty.
    pub all: Option<Vec<String>>,
    dialog: Option<Dialog>,
    busy: bool,
    message: Option<String>,
    sheet_focus: Option<FocusHandle>,
    back: crate::kit::sheet::Return,
}

impl Actions {
    /// Whether the row `id` is selected.
    pub fn has(&self, id: &str) -> bool {
        match &self.all {
            Some(out) => !out.iter().any(|x| x == id),
            None => self.marked.iter().any(|(x, _)| x == id),
        }
    }

    fn picked(&self) -> Picked {
        match &self.all {
            Some(out) => Picked {
                all: true,
                ids: out.clone(),
            },
            None => Picked {
                all: false,
                ids: self.marked.iter().map(|(id, _)| id.clone()).collect(),
            },
        }
    }
}

enum Dialog {
    Category(CategoryPicker),
    Preview { category: String, results: Value },
    Saved(Value),
}

fn categorize(ids: &[(String, String)], category: &str, preview: bool) -> Request {
    Request::post(
        "/transactions/categorize",
        Some(json!({
            "transaction_ids":ids.iter().map(|(id,_)|id).collect::<Vec<_>>(),
            "category":category,"dry_run":preview
        })),
    )
}

// A preview is approval for these identifiers in this order. Never ask
// the user to confirm a response belonging to a different selection.
fn matches_batch(response: &Value, marked: &[(String, String)], preview: bool) -> bool {
    response["dry_run"] == preview
        && response["results"].as_array().is_some_and(|rows| {
            rows.len() == marked.len()
                && rows.iter().zip(marked).all(|(row, (id, _))| {
                    row["transaction_id"].as_str() == Some(id.as_str())
                        && matches!(
                            row["result"].as_str(),
                            Some("changed" | "unchanged" | "refused")
                        )
                })
        })
}

fn summary(v: &Value) -> String {
    let rows = v["results"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    let count = |name: &str| rows.iter().filter(|r| r["result"] == name).count();
    format!(
        "{} {} · {} unchanged · {} refused",
        count("changed"),
        if v["dry_run"] == true {
            "would change"
        } else {
            "changed"
        },
        count("unchanged"),
        count("refused")
    )
}

/// A row's result in the batch's words.
fn result_words(result: &Value) -> String {
    if let Some(reason) = result["reason"].as_str() {
        return reason.to_string();
    }
    match result["result"].as_str() {
        Some("changed") => "Changes".into(),
        Some("unchanged") => "Unchanged".into(),
        Some("refused") => "Refused".into(),
        _ => "Unknown result".into(),
    }
}

impl SearchPage {
    /// Search: Enter or a click opens the result in its account's register.
    pub(super) fn activate(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.open_selected(w, cx)
    }

    /// The selection changed: its count and total follow.
    pub(super) fn selection_changed(&mut self, cx: &mut Context<Self>) {
        let picked = self.actions.picked();
        let query = self.params(0);
        let (rows, backend) = (self.paged.total(), self.backend.clone());
        self.total
            .update(cx, |t, cx| t.show(picked, query, rows, backend, cx));
        cx.notify();
    }

    /// Ctrl+A, Select All: every row the filters match, on every page.
    pub(super) fn select_all(&mut self, cx: &mut Context<Self>) {
        if self.paged.is_empty() || self.actions.dialog.is_some() {
            return;
        }
        self.actions.marked.clear();
        self.actions.all = Some(Vec::new());
        self.selection_changed(cx);
    }

    /// Space, Ctrl-click: the focused row in or out of the selection.
    pub(super) fn toggle_mark(&mut self, cx: &mut Context<Self>) {
        let Some((tx, _)) = self.shown(self.selected, cx) else {
            return;
        };
        let on = !self.actions.has(&tx.id);
        self.mark(self.selected, on, cx);
        self.selection_changed(cx);
    }

    /// Change category… for the selection: the picker in the side sheet.
    fn choose_category(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.actions.marked.is_empty() {
            self.toggle_mark(cx);
        }
        if self.actions.marked.is_empty() {
            return;
        }
        let picker = CategoryPicker::new(
            &self.categories,
            &[],
            "",
            "",
            Offer::default(),
            w,
            cx,
            |_, _, _, cx| cx.notify(),
        );
        self.actions.back.remember(w, cx);
        picker.focus(w, cx);
        self.actions.dialog = Some(Dialog::Category(picker));
        self.actions.message = None;
        cx.notify();
    }

    fn action_request(&mut self, request: Request, cx: &mut Context<Self>) {
        let Some(backend) = self.backend.clone() else {
            return;
        };
        if self.actions.busy {
            return;
        }
        self.timer = None;
        let generation = self.paged.generation();
        self.actions.busy = true;
        self.actions.message = None;
        let preview = request
            .body
            .as_ref()
            .filter(|b| b["dry_run"] == true)
            .and_then(|v| v["category"].as_str())
            .map(str::to_owned);
        send(
            backend,
            request.method,
            request.path,
            request.body,
            cx,
            move |p, reply, cx| {
                if generation != p.paged.generation() {
                    return;
                }
                p.actions.busy = false;
                match reply {
                    Err(f) => {
                        p.actions.message = Some(crate::pages::account::sentence(&f));
                        if let Some(net) = f.net {
                            p.state.update(cx, |s, cx| s.request_failed(&net, cx));
                        }
                    }
                    Ok(results)
                        if !matches_batch(&results, &p.actions.marked, preview.is_some()) =>
                    {
                        p.actions.message = Some(
                            "Incomplete categorization result. Refresh before trying again.".into(),
                        );
                    }
                    Ok(results) => {
                        if let Some(category) = preview {
                            p.actions.dialog = Some(Dialog::Preview { category, results });
                        } else {
                            let current = p.selected;
                            if let Some(c) = p.controls.as_mut() {
                                c.invalidate_review();
                            }
                            let marked = std::mem::take(&mut p.actions.marked);
                            p.run(p.query.clone(), cx);
                            p.resume = Some(current);
                            p.actions.marked = marked;
                            p.actions.dialog = Some(Dialog::Saved(results));
                            for path in ["/attention/summary", "/accounts"] {
                                crate::reads::refresh(path, cx);
                            }
                        }
                    }
                }
                cx.notify();
            },
        );
        cx.notify();
    }

    fn dismiss_action(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.actions.busy {
            return;
        }
        if matches!(self.actions.dialog, Some(Dialog::Saved(_))) {
            self.actions.marked.clear();
            self.selection_changed(cx);
        }
        self.actions.dialog = None;
        self.actions.message = None;
        let focus = self.focus.clone();
        self.actions.back.restore(&focus, w, cx);
        cx.notify();
    }

    /// The sheet's next step: Preview changes, Apply category, Done.
    fn batch_next(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        match &self.actions.dialog {
            Some(Dialog::Category(picker)) => match picker.value(cx).filter(|s| !s.is_empty()) {
                Some(category) => {
                    self.action_request(categorize(&self.actions.marked, &category, true), cx)
                }
                None => {
                    self.actions.message = Some("Choose a category.".into());
                    cx.notify();
                }
            },
            Some(Dialog::Preview { category, .. }) => {
                let category = category.clone();
                self.action_request(categorize(&self.actions.marked, &category, false), cx);
            }
            Some(Dialog::Saved(_)) => self.dismiss_action(w, cx),
            None => {}
        }
    }

    /// Change category for the selection, in the side sheet over the list: the category, then
    /// its preview (what would change, row by row), then the result.
    pub(super) fn dialog_view(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let focus = self
            .actions
            .sheet_focus
            .get_or_insert_with(|| cx.focus_handle())
            .clone();
        let dialog = self.actions.dialog.as_ref()?;
        let n = self.actions.marked.len();
        let label_of = |id: &str| {
            self.actions
                .marked
                .iter()
                .find(|(key, _)| key == id)
                .map(|(_, name)| name.clone())
                .unwrap_or_else(|| id.to_string())
        };
        let border = hsla(tokens(cx).border);
        let line = |text: String| {
            div()
                .text_sm()
                .py_1()
                .border_b_1()
                .border_color(border)
                .child(text)
        };
        let mut body = div().flex().flex_col().gap_3();
        let (save, done) = match dialog {
            Dialog::Category(picker) => {
                body = body.child(
                    Field::new("batch-category-field", "Category")
                        .child(picker.element("batch-category", "Category")),
                );
                let mut list = div().flex().flex_col();
                for (_, label) in &self.actions.marked {
                    list = list.child(line(label.clone()));
                }
                body = body.child(Field::new("batch-rows", "Transactions").child(list));
                ("Preview changes", false)
            }
            Dialog::Preview { results, .. } | Dialog::Saved(results) => {
                let category = match dialog {
                    Dialog::Preview { category, .. } => Some(category.as_str()),
                    _ => None,
                };
                let preview = category.is_some();
                body = body.child(
                    div()
                        .id("batch-summary")
                        .role(Role::Status)
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .child(summary(results)),
                );
                if let Some(category) = category {
                    let name = self.names.value_label(category, false);
                    body = body.child(note(
                        format!(
                            "Category: {name}. Posted entries use a reversal and replacement. Refused rows remain unchanged."
                        ),
                        cx,
                    ));
                }
                let mut list = div().flex().flex_col();
                for result in results["results"].as_array().into_iter().flatten() {
                    let id = result["transaction_id"].as_str().unwrap_or_default();
                    list = list.child(line(format!("{} · {}", label_of(id), result_words(result))));
                }
                body = body.child(list);
                if preview {
                    ("Apply category", false)
                } else {
                    ("Done", true)
                }
            }
        };
        let this = cx.entity().downgrade();
        let next = {
            let this = this.clone();
            move |w: &mut Window, cx: &mut App| {
                this.update(cx, |p, cx| p.batch_next(w, cx)).ok();
            }
        };
        let cancel = move |w: &mut Window, cx: &mut App| {
            this.update(cx, |p, cx| p.dismiss_action(w, cx)).ok();
        };
        let mut sheet = Sheet::new("batch-form", "Change category")
            .buttons("batch")
            .context(crate::kit::values::plural(
                n as i64,
                "transaction",
                "transactions",
            ))
            .focus(&focus)
            .child(body)
            .error(self.actions.message.clone())
            .save(save, true, self.actions.busy)
            .on_save(next)
            .on_cancel(cancel)
            .over_page();
        if done {
            sheet = sheet.cancel_label("Close");
        }
        Some(sheet.render(cx).into_any_element())
    }

    /// The selection bar, above the list while rows are selected (finding T5).
    pub(super) fn action_bar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let count = self.actions.marked.len();
        if self.total.read(cx).is_empty() {
            return None;
        }
        let agent = agent_panel::agent_name(cx);
        let mut bar = div()
            .id("selection-bar")
            .debug_selector(|| "selection-bar".to_string())
            .role(Role::Toolbar)
            .aria_label("Selection")
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .px_3()
            .py_1p5()
            .rounded_md()
            .bg(hsla(tokens(cx).selected_row))
            // Room for a usual total, so the buttons do not move when it arrives.
            .child(div().min_w(gpui::rems(13.0)).child(self.total.clone()));
        if self.actions.all.is_some() {
            bar = bar.child(note(
                "To change their category or inspect them, choose rows one by one.",
                cx,
            ));
        } else if count <= CATEGORY_LIMIT {
            bar = bar.child(tag(
                "batch",
                controls::button("batch", "Change category…", Kind::Standard)
                    .on_press(ui::pressed(cx, |p, w, cx| p.choose_category(w, cx))),
            ));
        } else {
            bar = bar.child(note("Select at most 500 per category change.", cx));
        }
        for (i, rows) in self.actions.marked.chunks(SELECTION_LIMIT).enumerate() {
            let ids: Vec<_> = rows.iter().map(|(id, _)| id.clone()).collect();
            let label = if count <= SELECTION_LIMIT {
                format!("Inspect or ask {agent}")
            } else {
                format!(
                    "Inspect {}–{}",
                    i * SELECTION_LIMIT + 1,
                    i * SELECTION_LIMIT + ids.len()
                )
            };
            bar = bar.child(tag(
                format!("inspect-{i}"),
                controls::button(format!("inspect-{i}"), label, Kind::Standard).on_press(
                    move |w, cx| {
                        shell::navigate(
                            Route::Selection {
                                ids: ids.clone(),
                                note: "Selected from transactions".into(),
                            },
                            w,
                            cx,
                        );
                    },
                ),
            ));
        }
        bar = bar
            .child(tag(
                "copy-marks",
                controls::command("copy-marks", "Copy", CommandId::CopyRows, Kind::Quiet)
                    .on_press(ui::pressed(cx, |p, _, cx| p.copy_rows(cx))),
            ))
            .child(tag(
                "clear-marks",
                controls::button("clear-marks", "Clear selection", Kind::Quiet).on_press(
                    ui::pressed(cx, |p, _, cx| {
                        p.actions.marked.clear();
                        p.actions.all = None;
                        p.selection_changed(cx);
                    }),
                ),
            ));
        Some(bar.into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn review_and_apply_send_the_same_identifiers_and_category() {
        let marked = vec![
            ("abc".into(), "first".into()),
            ("xyz".into(), "second".into()),
        ];
        let mut preview = categorize(&marked, "expenses.food", true);
        assert_eq!(preview.path, "/transactions/categorize");
        assert_eq!(preview.method, "POST");
        let body = preview.body.as_mut().unwrap();
        assert_eq!(body["transaction_ids"], json!(["abc", "xyz"]));
        assert_eq!(body["dry_run"], true);
        body["dry_run"] = json!(false);
        assert_eq!(preview, categorize(&marked, "expenses.food", false));
    }
    #[test]
    fn mismatched_preview_never_goes_to_approval() {
        let rows = vec![("abc".into(), "first".into())];
        let preview =
            json!({"dry_run":true,"results":[{"transaction_id":"abc","result":"changed"}]});
        assert!(matches_batch(&preview, &rows, true));
        assert!(!matches_batch(&preview, &rows, false));
        assert!(!matches_batch(
            &preview,
            &[("xyz".into(), "other".into())],
            true
        ));
        assert!(!matches_batch(&preview, &[], true));
    }

    #[test]
    fn reports_partial_refusals_without_counting_them_as_changes() {
        let answer = json!({"dry_run":true,"results":[{"result":"changed"},{"result":"refused","reason":"closed"},{"result":"unchanged"}]});
        assert_eq!(summary(&answer), "1 would change · 1 unchanged · 1 refused");
    }
}
