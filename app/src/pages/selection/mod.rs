//! Selected transactions (finding T6): the rows a selection names, as a table (date, payee,
//! category, amount, account and the AI's answer once asked), under the page header with
//! "Send to AI for categorization" as its main action. Enter or a click on a row opens it in
//! its account's register. Selections carry only ids and a note. Values come from the
//! signed-in user's server.
use crate::attention::words::{date, money};
use crate::nav::Route;
use crate::net::NetError;
use crate::pages::{
    Page,
    bills::widgets::{error, note},
};
use crate::register::{forms::ask_result_words, rows::Names};
use crate::shell::{agent_panel::Anchor, state::AppState};
use crate::ui::{self, PressExt as _};
use gpui::{
    App, Context, Entity, FocusHandle, Focusable, IntoElement, Render, Role, Window, div,
    prelude::*,
};
use gpui_component::Disableable as _;
use serde_json::{Value, json};

const ASK_MAX: usize = 100;
fn path(ids: &[String]) -> String {
    let mut q = url::form_urlencoded::Serializer::new(String::new());
    for id in ids {
        q.append_pair("id", id);
    }
    format!("/transactions/selection?{}", q.finish())
}
fn ask_body(ids: &[String]) -> Value {
    json!({"transaction_ids":&ids[..ids.len().min(ASK_MAX)],"dry_run":false})
}
fn results(out: &Value) -> &[Value] {
    out["results"].as_array().map_or(&[], Vec::as_slice)
}
fn current(result: &Value) -> Option<&str> {
    result["current_id"]
        .as_str()
        .or_else(|| result["transaction_id"].as_str())
}
fn follow(ids: &mut [String], out: &Value) {
    for id in ids {
        if let Some(next) = results(out)
            .iter()
            .find(|r| r["transaction_id"].as_str() == Some(id.as_str()))
            .and_then(current)
        {
            *id = next.to_owned();
        }
    }
}
fn summary(out: &Value) -> String {
    let mut parts = vec![format!("Asked about {} transactions", out["asked"])];
    if let Some(counts) = out["counts"].as_object() {
        for (key, count) in counts {
            if count.as_u64().unwrap_or(0) > 0 {
                parts.push(format!(
                    "{} {}",
                    count,
                    crate::kit::values::humanize(key).to_lowercase()
                ));
            }
        }
    }
    if let Some(problem) = out["provider_error"].as_str() {
        parts.push(format!("Provider failed ({problem})"));
    }
    parts.join(" · ")
}

pub struct SelectionPage {
    state: Entity<AppState>,
    focus: FocusHandle,
    ids: Vec<String>,
    note: String,
    rows: Vec<Value>,
    configured: bool,
    busy: bool,
    problem: Option<String>,
    answers: Value,
    /// The focused row of the table.
    focused: usize,
    shared: Entity<crate::pages::account::shared::Shared>,
}
impl Focusable for SelectionPage {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}
impl Page for SelectionPage {
    fn draws_header(&self) -> bool {
        true
    }

    fn route(&self) -> Route {
        Route::Selection {
            ids: self.ids.clone(),
            note: self.note.clone(),
        }
    }
    fn anchor(&self, _: &Window, _: &App) -> Option<Anchor> {
        Some(Anchor::page(&self.route()))
    }
}

impl SelectionPage {
    pub fn new(
        state: Entity<AppState>,
        ids: Vec<String>,
        note: String,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        // The app's lists of accounts and categories name the rows' paths.
        let shared = crate::pages::account::shared::shared(&state, cx);
        cx.observe(&shared, |_, _, cx| cx.notify()).detach();
        let mut page = Self {
            focused: 0,
            shared,
            state,
            focus: cx.focus_handle().tab_stop(true),
            ids,
            note,
            rows: vec![],
            configured: false,
            busy: false,
            problem: None,
            answers: Value::Null,
        };
        page.fetch(false, cx);
        page
    }
    fn fetch(&mut self, ask: bool, cx: &mut Context<Self>) {
        if self.busy || self.ids.is_empty() {
            return;
        }
        let Some(api) = self.state.read(cx).api.clone() else {
            self.problem = Some("Sign in to see selected transactions.".into());
            return;
        };
        self.busy = true;
        self.problem = None;
        cx.notify();
        let ids = self.ids.clone();
        let rx = crate::net::spawn(async move {
            if ask {
                return api
                    .send_json(
                        reqwest::Method::POST,
                        "/categorize/ask",
                        Some(&ask_body(&ids)),
                    )
                    .await
                    .map(|out| (out, None));
            }
            let rows = api.get_json::<Vec<Value>>(&path(&ids)).await?;
            let configured = api
                .get_json::<Value>("/categorize/status")
                .await
                .is_ok_and(|s| s["configured"] == true);
            Ok::<_, NetError>((Value::Null, Some((rows, configured))))
        });
        cx.spawn(async move |weak, cx| {
            let answer = rx
                .recv()
                .await
                .unwrap_or_else(|e| Err(NetError::Other(e.to_string())));
            weak.update(cx, |this, cx| {
                this.busy = false;
                match answer {
                    Ok((_, Some((rows, configured)))) => {
                        this.rows = rows;
                        this.configured = configured;
                    }
                    Ok((out, None)) => {
                        follow(&mut this.ids, &out);
                        this.answers = out;
                        this.rows.clear();
                        for p in ["/transactions", "/attention/summary"] {
                            crate::reads::refresh(p, cx);
                        }
                        this.fetch(false, cx);
                    }
                    Err(e) => {
                        this.state.update(cx, |s, cx| s.request_failed(&e, cx));
                        this.problem = Some(crate::kit::notice::read_failure(&e));
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
}

impl SelectionPage {
    /// Row `ix`'s account, for Enter: its id and name.
    fn account_of(&self, ix: usize, cx: &App) -> Option<(String, String, String)> {
        let row = self.rows.get(ix)?;
        let path = row["account_path"].as_str()?;
        let a = self
            .shared
            .read(cx)
            .accounts
            .iter()
            .find(|a| a.path == path)?;
        Some((
            a.id.clone(),
            a.name.clone(),
            row["id"].as_str()?.to_string(),
        ))
    }

    /// Enter or a click: the row in its account's register.
    fn open(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.focused = ix;
        if let Some((id, name, tx)) = self.account_of(ix, cx) {
            crate::shell::open_transaction(Route::Account { id, name }, &tx, window, cx);
        }
    }

    fn move_by(&mut self, by: isize, cx: &mut Context<Self>) {
        self.focused = crate::kit::table::moved(self.focused, by, self.rows.len());
        cx.notify();
    }
}

impl Render for SelectionPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        use crate::commands::{OpenItem, SelectFirst, SelectLast, SelectNext, SelectPrev};
        use crate::kit::controls::{self, Kind};
        use crate::kit::table::{Column, Row, Table};
        let can_ask = self.configured && !self.rows.is_empty() && !self.busy;
        let mut header = crate::kit::page_header::PageHeader::new("Selected transactions");
        if !self.note.is_empty() {
            header = header.fact(self.note.clone());
        }
        header = header.fact(crate::kit::values::plural(
            self.ids.len() as i64,
            "transaction",
            "transactions",
        ));
        header = header.menu(
            controls::button("selection-reload", "Refresh", Kind::Standard)
                .disabled(self.busy)
                .on_press(ui::pressed(cx, |this, _, cx| this.fetch(false, cx))),
        );
        if can_ask {
            header = header.action(
                controls::button("selection-ask", "Send to AI for categorization", Kind::Main)
                    .on_press(ui::pressed(cx, |this, _, cx| this.fetch(true, cx))),
            );
        }
        let mut page = div()
            .id("selection-page")
            .role(Role::Main)
            .aria_label("Selected transactions")
            .size_full()
            .flex()
            .flex_col()
            .gap_3()
            .p_4()
            .child(header);
        if self.ids.is_empty() {
            return page.child(note("This link names no transactions.", cx));
        }
        if let Some(e) = &self.problem {
            page = page.child(error("selection-error", e.clone(), cx));
        }
        if self.busy {
            page = page.child(note("Working…", cx));
        }
        if can_ask {
            page = page.child(note(format!("Purser sends the payee, bank text and amount for the first {} of {} transactions to your AI provider. Existing categories can change.",self.ids.len().min(ASK_MAX),self.ids.len()),cx));
        }
        if !self.answers.is_null() {
            page = page.child(note(summary(&self.answers), cx));
        }
        let shared = self.shared.read(cx);
        let names = crate::kit::values::Names::new(
            shared
                .categories
                .iter()
                .chain(shared.accounts.iter())
                .map(|n| (n.path.as_str(), n.name.as_str())),
        );
        let asked = !self.answers.is_null();
        let mut columns = vec![
            Column::date("date", "Date"),
            Column::words("payee", "Payee", gpui::rems(14.)),
            Column::words("category", "Category", gpui::rems(20.)),
            Column::amount("amount", "Amount"),
            Column::words("account", "Account", gpui::rems(10.)),
        ];
        if asked {
            columns.push(Column::fill("answer", "AI"));
        }
        let rows: Vec<Row> = self
            .rows
            .iter()
            .enumerate()
            .map(|(ix, row)| {
                let value = |key: &str| row[key].as_str().unwrap_or_default().to_string();
                let payee = Some(value("payee"))
                    .filter(|p| !p.is_empty())
                    .unwrap_or_else(|| value("description"));
                let category = match value("category_path") {
                    p if p.is_empty() => "Uncategorized".to_string(),
                    p => names.with_parents(&p),
                };
                let account = names.name(&value("account_path"));
                let amount = money(row["amount"].as_str());
                let answer = results(&self.answers)
                    .iter()
                    .find(|r| current(r) == row["id"].as_str())
                    .map(|r| {
                        let n = Names::new(
                            r.as_object()
                                .into_iter()
                                .flat_map(|fields| fields.values())
                                .filter_map(Value::as_str)
                                .map(|s| (s, s)),
                        );
                        ask_result_words(r, &n, crate::bills::rows::sign(&value("amount")) > 0)
                    });
                let label = format!(
                    "{payee}, {amount}, {}, {category}, in {account}",
                    date(row["date"].as_str().unwrap_or_default())
                );
                let mut r = Row::item(format!("selection-{ix}"), label)
                    .cell(date(row["date"].as_str().unwrap_or_default()))
                    .cell(payee)
                    .cell(category)
                    .cell(amount)
                    .cell(account);
                if asked {
                    r = r.cell(answer.unwrap_or_default());
                }
                r.on_press(std::rc::Rc::new(ui::pressed(
                    cx,
                    move |this: &mut Self, w, cx| this.open(ix, w, cx),
                )))
            })
            .collect();
        let table = Table::new("selection-table", "Selected transactions", columns)
            .rows(rows)
            .focused(Some(self.focused))
            .track_focus(&self.focus)
            .empty(if self.busy {
                "Loading…"
            } else {
                "None of these transactions could be read."
            })
            .render(window, cx)
            .flex_1()
            .min_h_0()
            .on_action(cx.listener(|this, _: &SelectNext, _, cx| this.move_by(1, cx)))
            .on_action(cx.listener(|this, _: &SelectPrev, _, cx| this.move_by(-1, cx)))
            .on_action(cx.listener(|this, _: &SelectFirst, _, cx| {
                this.focused = 0;
                cx.notify()
            }))
            .on_action(cx.listener(|this, _: &SelectLast, _, cx| {
                this.focused = this.rows.len().saturating_sub(1);
                cx.notify()
            }))
            .on_action(cx.listener(|this, _: &OpenItem, w, cx| this.open(this.focused, w, cx)));
        page.child(table)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preserves_order_encodes_ids_and_follows_replacements() {
        let mut ids = vec!["a&b".into(), "c".into(), "d".into()];
        assert_eq!(path(&ids), "/transactions/selection?id=a%26b&id=c&id=d");
        follow(
            &mut ids,
            &json!({"results":[{"transaction_id":"a&b","current_id":"e"},{"transaction_id":"d","current_id":null}]}),
        );
        assert_eq!(ids, ["e", "c", "d"]);
    }
    #[test]
    fn asks_only_the_first_hundred() {
        let ids = (0..102).map(|n| n.to_string()).collect::<Vec<_>>();
        assert_eq!(
            ask_body(&ids),
            json!({"transaction_ids":ids[..100],"dry_run":false})
        );
    }
}
