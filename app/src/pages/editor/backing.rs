//! The bank rows that settle a split's account legs. A shared merge must
//! survive ordinary memo edits. The server expects its backing ids omitted.
use super::*;
use crate::bills::form::{from_units, to_units};
use crate::register::{Backend, wire::Tx};
use serde_json::{Value, json};

#[derive(Default)]
pub(super) struct Backing {
    pub(super) source: Option<(Backend, String)>,
    saved: Vec<Value>,
    pub(super) lines: Vec<Line>,
    pub(super) original_total: Option<String>,
    pub(super) total: Option<Entity<InputState>>,
    pub(super) confirm: Option<usize>,
}

#[derive(Default)]
pub(super) struct Line {
    ids: Vec<String>,
    candidates: Option<Result<Vec<Value>, String>>,
    request: Option<String>,
}
fn ids(v: &Value) -> Vec<String> {
    v["backing_ids"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(String::from)
        .collect()
}
fn target(v: &str) -> Option<&str> {
    v.strip_prefix('[')?
        .strip_suffix(']')
        .filter(|s| !s.is_empty())
}
fn candidates_path(tx: &str, line: &SplitLine) -> Option<String> {
    let account = target(&line.category)?;
    let amount = from_units(to_units(&line.amount)?.checked_neg()?);
    Some(crate::bills::with_query(
        &format!("/transactions/{tx}/split/candidates"),
        &[("account", account), ("amount", &amount)],
    ))
}
fn line_body(line: &SplitLine, selected: &[String], saved: Option<&Value>, posted: bool) -> Value {
    let mut v = json!({"category":line.category,"amount":line.amount.trim()});
    if !line.memo.trim().is_empty() {
        v["memo"] = json!(line.memo.trim());
    }
    let backing = if target(&line.category).is_some() {
        selected
    } else {
        &[]
    };
    let unchanged = saved.is_some_and(|s| {
        let mut old = ids(s);
        old.sort();
        let mut new = backing.to_vec();
        new.sort();
        s["target"] == line.category && !s["merge_id"].is_null() && old == new
    });
    if !(posted && unchanged) {
        v["backing_ids"] = json!(backing);
    }
    if saved.is_some_and(|s| s["takes_difference"] == true) && target(&line.category).is_none() {
        v["takes_difference"] = json!(true);
    }
    v
}

impl SplitEditor {
    pub(crate) fn attach(&mut self, b: Backend, tx: &Tx) {
        self.backing.source = Some((b, tx.id.clone()));
        self.backing
            .lines
            .resize_with(self.draft.lines.len(), Line::default);
        if tx.status == "posted" && tx.split_lines > 0 {
            for a in &mut self.accounts {
                a.closed_at = None;
            }
        }
    }
    pub(crate) fn load_detail(
        &mut self,
        tx: &Tx,
        v: &Value,
        existing: bool,
        cx: &mut Context<Self>,
    ) {
        let split = &v["split"];
        if let Some(path) = split["account_path"].as_str() {
            self.account_path = path.into();
        }
        let mut draft = SplitDraft::from_detail(tx, v);
        if let Some(amount) = v["amount"].as_str() {
            draft.total = crate::register::forms::edit_text(Some(amount));
        }
        if existing && tx.status == "posted" {
            self.backing.original_total = Some(draft.total.clone());
        }
        self.backing.saved = split["lines"].as_array().cloned().unwrap_or_default();
        self.backing.lines = self
            .backing
            .saved
            .iter()
            .map(|l| Line {
                ids: ids(l),
                ..Default::default()
            })
            .collect();
        self.set_draft(draft, cx);
        self.was_split = existing;
        self.busy = false;
    }
    pub(crate) fn body(&self, d: &SplitDraft) -> Value {
        let posted = self.backing.original_total.is_some();
        let lines = d
            .lines
            .iter()
            .enumerate()
            .filter(|(_, line)| !line.category.is_empty())
            .map(|(i, line)| {
                let selected = self
                    .backing
                    .lines
                    .get(i)
                    .map_or(&[][..], |l| l.ids.as_slice());
                line_body(line, selected, self.backing.saved.get(i), posted)
            })
            .collect::<Vec<_>>();
        let mut v = json!({"lines":lines});
        if let Some(previous) = &self.backing.original_total {
            v["account"] = json!(self.account_path);
            if previous != &d.total {
                v["amount"] = json!(d.total.trim());
            }
        } else {
            v["dry_run"] = json!(false);
        }
        v
    }
    pub(super) fn reset_leg(&mut self, index: usize, category_changed: bool) {
        self.backing.confirm = None;
        if let Some(line) = self.backing.lines.get_mut(index) {
            if category_changed {
                line.ids.clear();
            }
            line.candidates = None;
            line.request = None;
        }
    }
    pub(super) fn remove_leg(&mut self, index: usize) {
        self.backing.confirm = None;
        if index < self.backing.lines.len() {
            self.backing.lines.remove(index);
        }
        if index < self.backing.saved.len() {
            self.backing.saved.remove(index);
        }
        for line in &mut self.backing.lines {
            line.request = None;
        }
    }
    pub(super) fn total_input(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.backing.total.is_none()
            && let Some(total) = self.backing.original_total.clone()
        {
            let input = cx.new(|cx| {
                let mut i = InputState::new(w, cx);
                i.set_value(total, w, cx);
                i
            });
            cx.subscribe_in(&input, w, |this, input, ev: &InputEvent, _, cx| {
                if let InputEvent::Change = ev {
                    this.draft.total = input.read(cx).value().to_string();
                    cx.notify();
                }
            })
            .detach();
            self.backing.total = Some(input);
        }
    }
    /// Read the bank rows of every account line that has an amount and has none read yet.
    pub(super) fn load_bank_rows(&mut self, cx: &mut Context<Self>) {
        for i in 0..self.draft.lines.len() {
            let waiting = self
                .backing
                .lines
                .get(i)
                .is_some_and(|l| l.candidates.is_none() && l.request.is_none());
            let wanted = self.backing.source.as_ref().is_some_and(|(_, id)| {
                candidates_path(id, &self.draft.lines[i]).is_some()
                    && to_units(&self.draft.lines[i].amount).is_some_and(|u| u != 0)
            });
            if waiting && wanted {
                self.find_rows(i, cx);
            }
        }
    }

    fn find_rows(&mut self, i: usize, cx: &mut Context<Self>) {
        let Some((backend, id)) = &self.backing.source else {
            return;
        };
        let Some(path) = candidates_path(id, &self.draft.lines[i]) else {
            return;
        };
        let Some(line) = self.backing.lines.get_mut(i) else {
            return;
        };
        line.request = Some(path.clone());
        line.candidates = None;
        crate::pages::account::send(
            backend.clone(),
            "GET",
            path.clone(),
            None,
            cx,
            move |this: &mut Self, r, cx| {
                if let Some(line) = this.backing.lines.get_mut(i)
                    && line.request.as_ref() == Some(&path)
                {
                    line.request = None;
                    line.candidates = Some(
                        r.map(|v| v["candidates"].as_array().cloned().unwrap_or_default())
                            .map_err(|f| crate::pages::account::sentence(&f)),
                    );
                    cx.notify();
                }
            },
        );
        cx.notify();
    }
    pub(super) fn leg(&self, i: usize, cx: &mut Context<Self>) -> gpui::Div {
        let mut body = div().flex().flex_col().gap_1();
        let draft = &self.draft.lines[i];
        let Some(line) = self.backing.lines.get(i) else {
            return body;
        };
        if target(&draft.category).is_none() {
            return body;
        }
        let saved = self.backing.saved.get(i).filter(|v| {
            v["target"] == draft.category
                && ids(v) == line.ids
                && v["amount"].as_str().and_then(to_units) == to_units(&draft.amount)
        });
        if let Some(s) = saved {
            // A Keep matched nothing, so its undo is not "Undo match" (purser#1632).
            let undo = if s["merge_kind"] == "kept" {
                "Undo Keep"
            } else {
                "Undo match"
            };
            let release = if let Some(id) = s["backed_automatically"]["suggestion_id"].as_str() {
                Some(("Undo match", "POST", format!("/suggestions/{id}/undo")))
            } else {
                s["merge_id"]
                    .as_str()
                    .map(|id| (undo, "DELETE", format!("/merges/{id}")))
            };
            if s["unbacked"] == true {
                body = body.child(note("Waiting for a bank transaction.", cx));
            }
            if s["merge_kind"] == "kept" {
                body = body.child(note(
                    "Kept without waiting for another bank transaction.",
                    cx,
                ));
            }
            if let Some((label, method, path)) = release {
                let confirm = self.backing.confirm == Some(i);
                if confirm {
                    body=body.child(note("This returns the entry to waiting and closes this editor. Unsaved changes will be lost.",cx));
                }
                body = body.child(
                    ui::button(
                        format!("split-release-{i}"),
                        if confirm {
                            format!("Confirm {label}")
                        } else {
                            label.to_string()
                        },
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if this.backing.confirm == Some(i) {
                            cx.emit(SplitEditorEvent::Release(method, path.clone()));
                        } else {
                            this.backing.confirm = Some(i);
                            cx.notify();
                        }
                    })),
                );
            }
        }
        // The bank rows load by themselves (finding A13): while they do, say so.
        if line.request.is_some() {
            body = body.child(note("Loading bank transactions…", cx));
        } else if !line.ids.is_empty() {
            body = body.child(note(
                format!(
                    "{} selected",
                    crate::kit::values::plural(
                        line.ids.len() as i64,
                        "bank transaction",
                        "bank transactions"
                    )
                ),
                cx,
            ));
        }
        match &line.candidates {
            Some(Err(e)) => body = body.child(note(e.clone(), cx)),
            Some(Ok(rows)) => {
                if rows.is_empty() {
                    body = body.child(note("No matching bank transactions.", cx));
                }
                for (n, row) in rows.iter().enumerate() {
                    let Some(id) = row["id"].as_str().map(String::from) else {
                        continue;
                    };
                    let label = format!(
                        "{} {} · {} · {}",
                        if line.ids.contains(&id) { "✓" } else { "○" },
                        crate::kit::values::date_opt(row["date"].as_str()),
                        crate::kit::values::money(row["amount"].as_str(), &self.currency),
                        row["payee"]
                            .as_str()
                            .or_else(|| row["description"].as_str())
                            .unwrap_or_default()
                    );
                    body = body.child(ui::button(format!("split-bank-{i}-{n}"), label).on_click(
                        cx.listener(move |this, _, _, cx| {
                            let ids = &mut this.backing.lines[i].ids;
                            if ids.contains(&id) {
                                ids.retain(|v| v != &id);
                            } else {
                                ids.push(id.clone());
                            }
                            this.backing.confirm = None;
                            cx.notify();
                        }),
                    ));
                }
            }
            _ => {}
        }
        body
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn split_candidates_use_the_other_accounts_sign() {
        let l = SplitLine {
            category: "[assets.cash]".into(),
            amount: "-0.1234".into(),
            memo: String::new(),
        };
        let p = candidates_path("id", &l).unwrap();
        assert!(p.contains("account=assets.cash") && p.contains("amount=0.1234"));
    }
    #[test]
    fn shared_merge_is_omitted_unless_backing_changes() {
        let l = SplitLine {
            category: "[assets.cash]".into(),
            amount: "-20".into(),
            memo: "Edited".into(),
        };
        let saved = json!({"target":l.category,"merge_id":"m","backing_ids":["b","a"]});
        assert!(
            line_body(&l, &["a".into(), "b".into()], Some(&saved), true)
                .get("backing_ids")
                .is_none()
        );
        assert_eq!(
            line_body(&l, &[], Some(&saved), true)["backing_ids"],
            json!([])
        );
    }
}
