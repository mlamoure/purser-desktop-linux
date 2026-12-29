//! Budgets (the web's `pages/Budgets.tsx`, `budgets/LinesTable.tsx`, `NewBudgetPanel.tsx`; issue
//! #81, P4, L100). Every figure comes from the server; the page only says it in words.
//!
//! - The header: the budget as a choice with its state pill, Show archived, Manage (Rename…,
//!   Copy…, Make active, Archive… or Restore, Delete… shown switched off with its reason on the
//!   active budget), New budget (`n`).
//! - The period: Month or Year, the previous and next period around its name, This month (or
//!   This year) when another is shown (`[` and `]` step), and "Started October 2026 · notes".
//! - The web's four figures, Over budget in the negative colour.
//! - One table ([`table`]): Spending, Income and Yearly lines, children indented under their
//!   parent, "Everything else in Dining" with its own figures, the totals; per line its period,
//!   budget, actual, the budget bar (`charts::draw::budget_bar`), what is left and the year to
//!   date. Enter (or a click on the amount) edits the amount in its cell; Enter saves and moves
//!   down, Esc cancels. The row's ⋯ menu (or a right-click, the Menu key) has Ask about this,
//!   Edit amount, This month only…, Set amounts by month…, Use one amount every month and
//!   Remove….
//! - "Changes apply from" this period or the budget's start, and Add a category….
//! - The spending outside the budget, as the web lists it.
//!
//! Forms open in the side sheet ([`forms`]); what deletes asks first (`kit::dialog`).
mod forms;
mod model;
mod table;

use super::{Page, ViewState, account, bills::widgets::note, spending::shared::*};
use crate::{
    agent::api::ApiAnchor,
    appearance::{hsla, tokens},
    charts::{geometry::BudgetShape, model::budget_shapes, read::BudgetBar},
    commands::{
        AddItem, CommandId, Dismiss, EditItem, NextPeriod, OpenItem, OpenMenu, PERIOD, PrevPeriod,
        SelectFirst, SelectLast, SelectNext, SelectPageDown, SelectPageUp, SelectPrev,
    },
    kit::{
        controls::{self, Kind, Tone},
        dialog::Confirm,
        field::{Choice, Opt},
        menu::{At, Item, Menu},
        notice::{self, Notice},
        page_header::PageHeader,
        sheet::Return,
        values,
    },
    nav::Route,
    reads,
    shell::{
        agent_panel::{self, Anchor, AskKind},
        state::AppState,
    },
    ui::{self, PressExt as _},
};
use chrono::{Datelike, Months, NaiveDate as Date};
use forms::Form;
use gpui::{
    App, Bounds, Context, Entity, FocusHandle, Focusable, Pixels, Render, Window, div, prelude::*,
    px, rems,
};
use gpui_component::Selectable as _;
use gpui_component::input::InputState;
use model::View;
use serde_json::{Value, json};
use std::{cell::RefCell, collections::HashMap, rc::Rc};

/// A write the page sends: its method, path and body.
#[derive(Clone, Debug)]
struct Write {
    method: &'static str,
    path: String,
    body: Option<Value>,
}

impl Write {
    fn patch(id: &str, body: Value) -> Self {
        Self {
            method: "PATCH",
            path: format!("/budgets/{id}"),
            body: Some(body),
        }
    }
    fn lines(id: &str, lines: Vec<Value>) -> Self {
        Self {
            method: "PUT",
            path: format!("/budgets/{id}/lines"),
            body: Some(json!({ "lines": lines })),
        }
    }
}

/// What a write was for: where its result and its error go.
#[derive(Clone, Debug, PartialEq)]
enum Purpose {
    /// A form in the sheet: success closes it, a failure stays in it.
    Form,
    /// A line changed from its menu or a dialog (the category).
    Line(String),
    /// The budget itself (make active, archive, restore, delete).
    Budget,
    /// Restore, which may meet another budget of the same name (409: Rename and restore).
    Restore,
}

/// One item of the Manage menu or a line's menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Entry {
    Rename,
    Copy,
    MakeActive,
    Archive,
    Restore,
    Delete,
    Ask,
    EditAmount,
    MonthOnly,
    Seasonal,
    OneAmount,
    Remove,
    EndAfterYear,
}

/// A question the page asks before it writes.
struct Question {
    words: String,
    action: &'static str,
    destructive: bool,
    write: Write,
    purpose: Purpose,
}

/// An amount being edited in its cell.
struct Editing {
    category: String,
    input: Entity<InputState>,
    /// The amount it started from: Enter on it unchanged writes nothing.
    was: String,
    /// When it opened: the Enter that opened it can arrive a second time through the input
    /// method once the field has the focus, and must not save it.
    opened: std::time::Instant,
    error: Option<String>,
}

/// Budgets as the person left it, for Back (`Page::save_view`).
struct BudgetsView {
    id: String,
    month: Option<Date>,
    year: bool,
    archived: bool,
    from_start: bool,
    focused: Option<String>,
}

pub struct BudgetsPage {
    state: Entity<AppState>,
    focus: FocusHandle,
    table_focus: FocusHandle,
    data: Data,
    id: String,
    /// The first of the month on screen; in Year mode a month of that year.
    month: Option<Date>,
    /// The first of the ledger's month, and the ledger's day.
    today: Option<Date>,
    ledger_day: String,
    year: bool,
    archived: bool,
    from_start: bool,
    budget_choice: Choice,
    /// The focused row's key (a category, or `rest:` and its category).
    focused: Option<String>,
    editing: Option<Editing>,
    /// When an amount was last saved from its cell: the same Enter, repeated by the input
    /// method, must not open the next line for editing.
    saved_at: Option<std::time::Instant>,
    menu: Option<Menu<Entry>>,
    menu_line: Option<String>,
    /// Where the Manage button and each row's ⋯ were drawn, for their menus.
    bounds: Rc<RefCell<HashMap<String, Bounds<Pixels>>>>,
    /// The table's width as last drawn: which columns it has room for.
    table_width: Rc<std::cell::Cell<Pixels>>,
    form: Option<Form>,
    /// A rename asked for where there is no window (a refused restore), opened as it draws.
    pending_rename: Option<(bool, String, Option<String>)>,
    sheet_focus: FocusHandle,
    sheet_return: Return,
    question: Option<Question>,
    question_cancel: FocusHandle,
    busy: bool,
    /// The result of the last action, or its failure (sentence, server text).
    notice: Option<(notice::Kind, String, Option<String>)>,
    epoch: u64,
}

impl Focusable for BudgetsPage {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Page for BudgetsPage {
    fn route(&self) -> Route {
        Route::Budgets
    }
    fn draws_header(&self) -> bool {
        true
    }
    fn commands(&self) -> &'static [CommandId] {
        &[
            CommandId::AddItem,
            CommandId::EditItem,
            CommandId::PrevPeriod,
            CommandId::NextPeriod,
        ]
    }
    fn hints(&self) -> &'static [CommandId] {
        &[
            CommandId::SelectNext,
            CommandId::OpenItem,
            CommandId::OpenMenu,
            CommandId::PrevPeriod,
            CommandId::AddItem,
        ]
    }
    fn run_command(&mut self, id: CommandId, w: &mut Window, cx: &mut Context<Self>) -> bool {
        match id {
            CommandId::AddItem => self.open_new(None, w, cx),
            CommandId::EditItem => self.start_edit(None, w, cx),
            CommandId::PrevPeriod => self.step(-1, cx),
            CommandId::NextPeriod => self.step(1, cx),
            _ => return false,
        }
        true
    }
    fn anchor(&self, w: &Window, cx: &App) -> Option<Anchor> {
        if !self.table_focus.contains_focused(w, cx) {
            return None;
        }
        let category = self.focused.as_deref()?;
        Some(self.line_anchor(category))
    }
    fn save_view(&self, _: &Window, _: &App) -> Option<ViewState> {
        Some(ViewState::new(BudgetsView {
            id: self.id.clone(),
            month: self.month,
            year: self.year,
            archived: self.archived,
            from_start: self.from_start,
            focused: self.focused.clone(),
        }))
    }
    fn restore_view(&mut self, view: ViewState, _: &mut Window, cx: &mut Context<Self>) {
        let Some(v) = view.take::<BudgetsView>() else {
            return;
        };
        let reload = v.archived != self.archived;
        self.id = v.id;
        self.month = v.month;
        self.year = v.year;
        self.archived = v.archived;
        self.from_start = v.from_start;
        self.focused = v.focused;
        if reload {
            self.reload(cx);
        } else {
            let id = self.id.clone();
            self.id.clear();
            self.select(id, cx);
        }
    }
}

impl Report for BudgetsPage {
    fn reads(&mut self) -> &mut Data {
        &mut self.data
    }
    fn changed(&mut self, key: &str, cx: &mut Context<Self>) {
        match key {
            "clock" => {
                let day = txt(self.data.get(key), "ledger_today").to_string();
                self.today = day.parse::<Date>().ok().and_then(|d| d.with_day(1));
                self.ledger_day = day;
                if self.month.is_none() {
                    self.month = self.today;
                    self.report(cx);
                }
            }
            "budgets" => {
                if self.data.get(key).is_null() {
                    return;
                }
                let rows = list(self.data.get(key));
                let selected = rows
                    .iter()
                    .find(|b| txt(b, "id") == self.id)
                    .or_else(|| rows.iter().find(|b| b["is_active"] == true))
                    .or_else(|| rows.iter().find(|b| b["archived_at"].is_null()))
                    .or_else(|| rows.first());
                let id = selected
                    .map(|v| txt(v, "id"))
                    .unwrap_or_default()
                    .to_string();
                if id != self.id || self.data.get("detail").is_null() {
                    self.select(id, cx);
                }
            }
            "suggest" => self.fill_suggestions(cx),
            _ => {}
        }
    }
}

impl BudgetsPage {
    pub fn new(state: Entity<AppState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let budget_choice = Choice::new(
            Vec::new(),
            "",
            false,
            window,
            cx,
            |p: &mut Self, id, _, cx| {
                p.notice = None;
                p.select(id, cx);
            },
        );
        let mut p = Self {
            state,
            focus: cx.focus_handle().tab_stop(true),
            table_focus: cx.focus_handle().tab_stop(true),
            data: Data::default(),
            id: String::new(),
            month: None,
            today: None,
            ledger_day: String::new(),
            year: false,
            archived: false,
            from_start: false,
            budget_choice,
            focused: None,
            editing: None,
            saved_at: None,
            menu: None,
            menu_line: None,
            bounds: Rc::default(),
            table_width: Rc::default(),
            form: None,
            pending_rename: None,
            sheet_focus: cx.focus_handle(),
            sheet_return: Return::default(),
            question: None,
            question_cancel: cx.focus_handle(),
            busy: false,
            notice: None,
            epoch: 0,
        };
        on_session_change(&p.state, cx, |p| {
            p.data.clear();
            p.form = None;
            p.id.clear();
            p.notice = None;
            p.today = None;
            p.month = None;
            p.from_start = false;
            p.menu = None;
            p.editing = None;
            p.question = None;
            p.epoch += 1;
            p.busy = false;
        });
        cx.observe_global::<reads::Reads>(|p, cx| p.reload(cx))
            .detach();
        p.reload(cx);
        p
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        self.data.clear();
        self.epoch += 1;
        self.busy = false;
        self.data.watch("clock", "/clock", cx);
        self.data.watch("categories", "/categories", cx);
        self.data.watch(
            "budgets",
            &format!("/budgets?include_archived={}", self.archived),
            cx,
        );
        cx.notify();
    }

    fn select(&mut self, id: String, cx: &mut Context<Self>) {
        if id != self.id {
            self.editing = None;
            self.from_start = false;
        }
        self.id = id;
        self.data.remove("detail");
        if !self.id.is_empty() {
            self.data
                .watch("detail", &format!("/budgets/{}?history=true", self.id), cx);
        }
        self.report(cx);
    }

    /// The status route's period: "2026-12", or "2026" in Year mode.
    fn period(&self) -> String {
        self.month
            .map(|m| m.format(if self.year { "%Y" } else { "%Y-%m" }).to_string())
            .unwrap_or_default()
    }

    /// The period's name: "December 2026" or "2026".
    fn period_name(&self) -> String {
        match self.month {
            Some(m) if self.year => m.year().to_string(),
            Some(m) => values::month(&m.format("%Y-%m").to_string()),
            None => String::new(),
        }
    }

    fn is_current(&self) -> bool {
        match (self.month, self.today) {
            (Some(m), Some(t)) if self.year => m.year() == t.year(),
            (Some(m), Some(t)) => m == t,
            _ => true,
        }
    }

    fn view(&self) -> Option<View> {
        Some(View {
            month: self.month?,
            today: self.today?,
            year: self.year,
            from_start: self.from_start,
            starts: txt(self.data.get("detail"), "starts_on").parse().ok()?,
        })
    }

    fn report(&mut self, cx: &mut Context<Self>) {
        self.data.remove("status");
        self.data.remove("chart");
        if self.id.is_empty() || self.month.is_none() {
            cx.notify();
            return;
        }
        let period = self.period();
        self.data.watch(
            "status",
            &format!("/budgets/{}/status?period={period}", self.id),
            cx,
        );
        self.data.watch(
            "chart",
            &crate::charts::read::budget_path(&self.id, Some(&period)),
            cx,
        );
        cx.notify();
    }

    /// Step the period: a month, or a year in Year mode.
    fn step(&mut self, by: i32, cx: &mut Context<Self>) {
        let n = if self.year { 12 } else { 1 };
        let Some(m) = self.month else { return };
        let next = if by < 0 {
            m.checked_sub_months(Months::new(n))
        } else {
            m.checked_add_months(Months::new(n))
        };
        if let Some(d) = next.filter(|d| (1..=9999).contains(&d.year())) {
            self.month = Some(d);
            self.editing = None;
            self.report(cx);
        }
    }

    fn set_year(&mut self, year: bool, cx: &mut Context<Self>) {
        if self.year != year {
            self.year = year;
            self.editing = None;
            self.report(cx);
        }
    }

    // ---- names ---------------------------------------------------------------------------------

    /// A category's name (the web's `useCategoryNames`): its own name, else its last part.
    fn name(&self, path: &str) -> String {
        list(self.data.get("categories"))
            .iter()
            .find(|c| txt(c, "path") == path)
            .map(|c| txt(c, "name").to_string())
            .unwrap_or_else(|| values::path_leaf(path))
    }

    fn namer(&self) -> impl Fn(&str) -> String + '_ {
        move |p: &str| self.name(p)
    }

    fn line_anchor(&self, category: &str) -> Anchor {
        let name = self.name(category);
        Anchor {
            label: name.clone(),
            api: ApiAnchor::BudgetLine {
                category: category.to_string(),
                budget_id: self.id.clone(),
                period: self.period(),
                label: Some(name),
            },
        }
    }

    /// The budget's own line for `category` (current or upcoming), with its versions.
    fn own_line(&self, category: &str) -> Option<Value> {
        let detail = self.data.get("detail");
        list(&detail["lines"])
            .iter()
            .chain(list(&detail["upcoming_lines"]))
            .find(|l| txt(l, "category") == category)
            .cloned()
    }

    /// Whether a line's amount can be edited in the period on screen: it has a target then (a
    /// line ended since can still be edited in a period it covered).
    fn editable(&self, category: &str) -> Option<Value> {
        if !self.data.get("detail")["archived_at"].is_null() {
            return None;
        }
        let own = self.own_line(category)?;
        let view = self.view()?;
        let shown = view.shown(&own);
        let ok = !shown["amount"].is_null()
            && (own["ended"] != true || view.effective(txt(&own, "period")).is_some());
        ok.then_some(own)
    }

    /// The bars of the budget chart read, by category, on their one scale.
    fn bars(&self) -> HashMap<String, (BudgetBar, BudgetShape)> {
        let Ok(chart) = serde_json::from_value::<crate::charts::read::BudgetChart>(
            self.data.get("chart").clone(),
        ) else {
            return HashMap::new();
        };
        let shapes = budget_shapes(&chart);
        chart
            .groups
            .into_iter()
            .flat_map(|g| g.bars)
            .zip(shapes)
            .map(|(b, s)| (b.category.clone(), (b, s)))
            .collect()
    }

    // ---- writes --------------------------------------------------------------------------------

    fn submit(&mut self, write: Write, purpose: Purpose, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Some(api) = self.state.read(cx).api.clone() else {
            self.notice = Some((
                notice::Kind::Error,
                "Sign in to change a budget.".into(),
                None,
            ));
            cx.notify();
            return;
        };
        let Some(server) = account::backend(false, 0, Some(api), cx) else {
            return;
        };
        self.busy = true;
        cx.notify();
        let epoch = self.epoch;
        let created = write.method == "POST";
        let deleted = write.method == "DELETE";
        account::send(
            server,
            write.method,
            write.path,
            write.body,
            cx,
            move |p, result, cx| {
                if epoch != p.epoch {
                    return;
                }
                p.busy = false;
                match result {
                    Ok(body) => p.saved(purpose, body, created, deleted, cx),
                    Err(e) => p.failed(purpose, e, cx),
                }
                cx.notify();
            },
        );
    }

    fn saved(
        &mut self,
        purpose: Purpose,
        body: Value,
        created: bool,
        deleted: bool,
        cx: &mut Context<Self>,
    ) {
        if created {
            self.id = txt(&body, "id").into();
        }
        if deleted {
            self.id.clear();
        }
        match &purpose {
            Purpose::Form | Purpose::Restore => self.form = None,
            Purpose::Line(c) => {
                if self.editing.as_ref().is_some_and(|e| &e.category == c) {
                    self.editing = None;
                }
            }
            Purpose::Budget => {}
        }
        self.notice = None;
        // Our own write: read again what it changed (a live read keeps its last answer).
        let period = self.period();
        for path in [
            format!("/budgets?include_archived={}", self.archived),
            format!("/budgets/{}?history=true", self.id),
            format!("/budgets/{}/status?period={period}", self.id),
            crate::charts::read::budget_path(&self.id, Some(&period)),
        ] {
            reads::refresh(&path, cx);
        }
        reads::refresh("/budgets", cx);
        let id = self.id.clone();
        if created || deleted {
            self.reload(cx);
        } else {
            self.data.watch(
                "budgets",
                &format!("/budgets?include_archived={}", self.archived),
                cx,
            );
            self.id.clear();
            self.select(id, cx);
        }
    }

    fn failed(&mut self, purpose: Purpose, e: crate::bills::Failure, cx: &mut Context<Self>) {
        let (sentence, raw) = match &e.net {
            Some(net) => notice::error_sentence(net),
            None => (e.words.clone(), e.words.clone()),
        };
        let sentence = model::line_error_text(&sentence, &self.namer());
        let conflict = matches!(e.net.as_deref(), Some(crate::net::NetError::Status(409, _)));
        match purpose {
            Purpose::Restore if conflict => {
                let name = txt(self.data.get("detail"), "name").to_string();
                self.open_rename(
                    true,
                    &name,
                    Some(format!(
                        "Another budget is called {name}. Give this one a new name to restore it."
                    )),
                    cx,
                );
            }
            Purpose::Form => {
                if let Some(f) = self.form.as_mut() {
                    f.fail(sentence, conflict);
                }
            }
            _ => self.notice = Some((notice::Kind::Error, sentence, Some(raw))),
        }
    }

    fn editing_error(&mut self, category: &str, sentence: String, cx: &mut Context<Self>) {
        if let Some(e) = self.editing.as_mut().filter(|e| e.category == category) {
            e.error = Some(sentence);
        } else {
            self.notice = Some((notice::Kind::Error, sentence, None));
        }
        cx.notify();
    }

    // ---- the amount in its cell ----------------------------------------------------------------

    /// Edit the focused line's amount (or `category`'s) in its cell.
    fn start_edit(&mut self, category: Option<String>, w: &mut Window, cx: &mut Context<Self>) {
        let Some(category) = category.or_else(|| self.focused.clone()) else {
            return;
        };
        let Some(own) = self.editable(&category) else {
            return;
        };
        let Some(view) = self.view() else { return };
        let amount = view.shown(&own)["amount"]
            .as_str()
            .map(edit_text)
            .unwrap_or_default();
        let input = crate::kit::field::money_input(amount.clone(), "0.00", w, cx);
        // The field takes the focus once it is drawn (a field not yet in the window cannot).
        let field = input.clone();
        cx.defer_in(w, move |_, w, cx| {
            field.update(cx, |s, cx| {
                s.focus(w, cx);
                s.select_all(w, cx);
            });
        });
        self.focused = Some(category.clone());
        self.editing = Some(Editing {
            category,
            input,
            was: amount,
            opened: std::time::Instant::now(),
            error: None,
        });
        cx.notify();
    }

    fn cancel_edit(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.editing = None;
        w.focus(&self.table_focus, cx);
        cx.notify();
    }

    /// Enter in the cell: save the amount and move to the next line.
    fn save_cell(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(e) = &self.editing else { return };
        if e.opened.elapsed() < std::time::Duration::from_millis(300) {
            return;
        }
        let category = e.category.clone();
        let amount = e.input.read(cx).value().trim().to_string();
        let unchanged = amount == e.was;
        if amount.is_empty() || !model::valid(&amount) {
            self.editing_error(&category, "Enter an amount (0 or more).".into(), cx);
            return;
        }
        let (Some(own), Some(view)) = (self.own_line(&category), self.view()) else {
            return;
        };
        let write = Write::lines(&self.id, view.entries(&own, &amount, None));
        self.editing = None;
        self.saved_at = Some(std::time::Instant::now());
        self.move_focus(1, None, cx);
        w.focus(&self.table_focus, cx);
        if !unchanged {
            self.submit(write, Purpose::Line(category), cx);
        }
    }

    // ---- the table's focus ---------------------------------------------------------------------

    fn row_keys(&self) -> Vec<String> {
        table::focusable_keys(self)
    }

    fn move_focus(&mut self, by: isize, to: Option<bool>, cx: &mut Context<Self>) {
        let keys = self.row_keys();
        if keys.is_empty() {
            return;
        }
        let here = self
            .focused
            .as_ref()
            .and_then(|k| keys.iter().position(|x| x == k));
        let next = match (to, here) {
            (Some(false), _) => 0,
            (Some(true), _) => keys.len() - 1,
            (None, None) => 0,
            (None, Some(h)) => crate::kit::table::moved(h, by, keys.len()),
        };
        self.focused = Some(keys[next].clone());
        cx.notify();
    }

    // ---- menus ---------------------------------------------------------------------------------

    fn open_manage(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let detail = self.data.get("detail");
        if detail.is_null() {
            return;
        }
        let archived = !detail["archived_at"].is_null();
        let active = detail["is_active"] == true;
        let mut items = vec![Item::new(Entry::Rename, "rename", "Rename…")];
        if !archived {
            items.push(Item::new(Entry::Copy, "copy", "Copy…"));
            if !active {
                items.push(Item::new(Entry::MakeActive, "make-active", "Make active"));
            }
            items.push(Item::new(Entry::Archive, "archive", "Archive…"));
        } else {
            items.push(Item::new(Entry::Restore, "restore", "Restore"));
        }
        let delete = Item::new(Entry::Delete, "delete", "Delete…").destructive();
        items.push(if active {
            delete.hint(Some(DELETE_ACTIVE)).disabled()
        } else {
            delete
        });
        let at = self
            .bounds
            .borrow()
            .get("manage")
            .copied()
            .map(At::Below)
            .unwrap_or(At::Pointer(gpui::point(px(200.), px(120.))));
        let name = txt(detail, "name").to_string();
        self.menu_line = None;
        self.menu =
            Some(Menu::open(items, at, w, cx).named("budget-manage", format!("Manage {name}")));
        cx.notify();
    }

    fn open_line_menu(
        &mut self,
        category: String,
        at: Option<At>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let agent = agent_panel::agent_name(cx);
        let mut items =
            vec![Item::new(Entry::Ask, "ask", format!("Ask {agent} about this")).key("a")];
        if let (Some(own), Some(view)) = (self.editable(&category), self.view()) {
            items.push(
                Item::new(Entry::EditAmount, "edit", "Edit amount")
                    .key("Enter")
                    .group(),
            );
            let monthly = own["period"] == "monthly";
            if view.single_month(&own, "0").is_some() {
                items.push(Item::new(
                    Entry::MonthOnly,
                    "month-only",
                    format!("{} only…", self.period_name()),
                ));
            }
            if monthly {
                items.push(Item::new(
                    Entry::Seasonal,
                    "seasonal",
                    "Set amounts by month…",
                ));
                if !view.shown(&own)["month_amounts"].is_null() {
                    items.push(Item::new(
                        Entry::OneAmount,
                        "one-amount",
                        "Use one amount every month",
                    ));
                }
            }
            let year = self.removal_year();
            if !monthly && !self.from_start {
                items.push(
                    Item::new(Entry::Remove, "remove", format!("Remove from {year}…"))
                        .destructive(),
                );
                items.push(
                    Item::new(
                        Entry::EndAfterYear,
                        "end-after",
                        format!("Remove from {}…", year + 1),
                    )
                    .destructive(),
                );
            } else {
                items.push(Item::new(Entry::Remove, "remove", "Remove…").destructive());
            }
        }
        let at = at.unwrap_or_else(|| {
            self.bounds
                .borrow()
                .get(&format!("line:{category}"))
                .copied()
                .map(At::Below)
                .unwrap_or(At::Pointer(gpui::point(px(400.), px(300.))))
        });
        let name = self.name(&category);
        self.focused = Some(category.clone());
        self.menu_line = Some(category);
        self.menu = Some(
            Menu::open(items, at, w, cx)
                .named("budget-line-menu", format!("More actions for {name}")),
        );
        cx.notify();
    }

    fn close_menu(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(m) = self.menu.take() {
            let fallback = if self.menu_line.is_some() {
                self.table_focus.clone()
            } else {
                self.focus.clone()
            };
            m.close(&fallback, w, cx);
        }
        cx.notify();
    }

    /// The year a yearly line's removal starts in.
    fn removal_year(&self) -> i32 {
        self.view()
            .and_then(|v| v.effective("yearly"))
            .and_then(|d| d.get(..4).and_then(|y| y.parse().ok()))
            .or_else(|| self.today.map(|t| t.year()))
            .unwrap_or(1970)
    }

    fn choose(&mut self, entry: Entry, w: &mut Window, cx: &mut Context<Self>) {
        let line = self.menu_line.clone();
        self.close_menu(w, cx);
        let detail = self.data.get("detail").clone();
        let name = txt(&detail, "name").to_string();
        match entry {
            Entry::Rename => self.open_rename(false, &name, None, cx),
            Entry::Copy => self.open_new(Some(self.id.clone()), w, cx),
            Entry::MakeActive => self.submit(
                Write::patch(&self.id, json!({"active": true})),
                Purpose::Budget,
                cx,
            ),
            Entry::Archive => {
                let note = if detail["is_active"] == true {
                    " No budget will be active until you make another one active."
                } else {
                    ""
                };
                self.ask(
                    format!("Archive {name}? It leaves the list; you can restore it later.{note}"),
                    "Archive",
                    false,
                    Write::patch(&self.id, json!({"archived": true})),
                    Purpose::Budget,
                    w,
                    cx,
                );
            }
            Entry::Restore => self.submit(
                Write::patch(&self.id, json!({"archived": false})),
                Purpose::Restore,
                cx,
            ),
            Entry::Delete => {
                if detail["is_active"] == true {
                    self.notice = Some((notice::Kind::Info, DELETE_ACTIVE.into(), None));
                    cx.notify();
                    return;
                }
                self.ask(
                    format!("Delete {name} and all its lines? This cannot be undone."),
                    "Delete",
                    true,
                    Write {
                        method: "DELETE",
                        path: format!("/budgets/{}", self.id),
                        body: None,
                    },
                    Purpose::Budget,
                    w,
                    cx,
                );
            }
            Entry::Ask => {
                if let Some(c) = line {
                    let kind = agent_panel::take_pick(cx).unwrap_or(AskKind::Ask);
                    agent_panel::ask(kind, vec![self.line_anchor(&c)], w, cx);
                }
            }
            Entry::EditAmount => self.start_edit(line, w, cx),
            Entry::MonthOnly => {
                if let Some(c) = line {
                    self.open_month_only(c, w, cx);
                }
            }
            Entry::Seasonal => {
                if let Some(c) = line {
                    self.open_seasonal(c, w, cx);
                }
            }
            Entry::OneAmount => {
                if let (Some(c), Some(view)) = (line, self.view())
                    && let Some(own) = self.own_line(&c)
                {
                    let amount = view.shown(&own)["amount"]
                        .as_str()
                        .unwrap_or("0")
                        .to_string();
                    let entries = view.entries(&own, &amount, Some(Value::Null));
                    self.submit(Write::lines(&self.id, entries), Purpose::Line(c), cx);
                }
            }
            Entry::Remove | Entry::EndAfterYear => {
                if let Some(c) = line {
                    self.ask_remove(c, entry == Entry::EndAfterYear, w, cx);
                }
            }
        }
    }

    /// Remove a line, in the web's words: a monthly line from the month on screen, a yearly
    /// one from January of the year on screen or, with `next_year`, the year after.
    fn ask_remove(
        &mut self,
        category: String,
        next_year: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (Some(own), Some(view)) = (self.own_line(&category), self.view()) else {
            return;
        };
        let label = self.name(&category);
        let period = txt(&own, "period").to_string();
        let entry = view.removal(&category, &period, next_year);
        let when = if self.from_start {
            "? It goes from every month.".to_string()
        } else if period == "yearly" {
            let year = self.removal_year();
            if next_year {
                format!(" from {} on? It keeps its {year} target.", year + 1)
            } else {
                format!(" from {year} on? Its {year} target goes too; earlier years keep theirs.")
            }
        } else {
            let day = entry["effective_from"]
                .as_str()
                .map(String::from)
                .unwrap_or_else(|| self.ledger_day.clone());
            format!(
                " from {} on? Earlier months keep it.",
                model::month_label(&day)
            )
        };
        self.ask(
            format!("Remove {label} from this budget{when}"),
            "Remove",
            true,
            Write::lines(&self.id, vec![entry]),
            Purpose::Line(category),
            w,
            cx,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn ask(
        &mut self,
        words: String,
        action: &'static str,
        destructive: bool,
        write: Write,
        purpose: Purpose,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.question = Some(Question {
            words,
            action,
            destructive,
            write,
            purpose,
        });
        w.focus(&self.question_cancel, cx);
        cx.notify();
    }

    fn answered(&mut self, yes: bool, w: &mut Window, cx: &mut Context<Self>) {
        let Some(q) = self.question.take() else {
            return;
        };
        let fallback = if matches!(q.purpose, Purpose::Line(_)) {
            self.table_focus.clone()
        } else {
            self.focus.clone()
        };
        w.focus(&fallback, cx);
        if yes {
            self.submit(q.write, q.purpose, cx);
        }
        cx.notify();
    }
}

/// Why the active budget cannot be deleted (the web's words).
const DELETE_ACTIVE: &str =
    "The active budget cannot be deleted. Archive it or make another budget active first.";

/// A server amount as an amount to edit: "75.5000" becomes "75.50".
fn edit_text(amount: &str) -> String {
    crate::bills::form::edit_text(amount)
}

impl Render for BudgetsPage {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = tokens(cx);
        let budgets = list(self.data.get("budgets")).to_vec();
        let options: Vec<Opt> = budgets
            .iter()
            .map(|b| {
                let suffix = if b["is_active"] == true {
                    " (active)"
                } else if !b["archived_at"].is_null() {
                    " (archived)"
                } else {
                    ""
                };
                Opt::new(txt(b, "id"), format!("{}{suffix}", txt(b, "name")))
            })
            .collect();
        let id = self.id.clone();
        self.budget_choice.sync(options, &id, w, cx);
        if self.form.is_some() {
            self.sync_form(w, cx);
        }

        let detail = self.data.get("detail").clone();
        let archived = !detail["archived_at"].is_null();
        let active = detail["is_active"] == true;
        let mut header = PageHeader::new("Budgets");
        // The budget, its state and Show archived: one line under the title.
        let mut facts = div().flex().flex_wrap().items_center().gap_2();
        if !budgets.is_empty() {
            facts = facts
                .child(div().w(rems(16.)).child(self.budget_choice.element(
                    "budget-choice",
                    "Budget",
                    false,
                )))
                .when(active, |h| {
                    h.child(controls::state_pill("Active", Tone::Positive, cx))
                })
                .when(archived, |h| {
                    h.child(controls::state_pill("Archived", Tone::Neutral, cx))
                });
        }
        facts = facts.child(ui::tagged(
            "show-archived",
            controls::toggle_chip("show-archived", "Show archived", self.archived).on_press(
                ui::pressed(cx, |p, _, cx| {
                    p.archived = !p.archived;
                    p.reload(cx);
                }),
            ),
        ));
        header = header.fact_el(facts);
        if !detail.is_null() {
            let bounds = self.bounds.clone();
            header = header.menu(
                div()
                    .relative()
                    .child(ui::tagged(
                        "budget-manage-button",
                        controls::button("budget-manage-button", "Manage ▾", Kind::Standard)
                            .selected(self.menu.is_some() && self.menu_line.is_none())
                            .on_press(ui::pressed(cx, |p, w, cx| p.open_manage(w, cx))),
                    ))
                    .child(
                        gpui::canvas(
                            move |b, _, _| {
                                bounds.borrow_mut().insert("manage".into(), b);
                            },
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .size_full(),
                    ),
            );
        }
        header = header.action(ui::tagged(
            "new-budget",
            controls::command("new-budget", "New budget", CommandId::AddItem, Kind::Main)
                .on_press(ui::pressed(cx, |p, w, cx| p.open_new(None, w, cx))),
        ));

        let mut body = div()
            .id("budgets-body")
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_y_scroll()
            .p_4()
            .flex()
            .flex_col()
            .gap_3()
            .child(header);
        if let Some((kind, words, details)) = self.notice.clone() {
            let mut n = Notice::new("budget-notice", kind, words).dismissible(ui::pressed(
                cx,
                |p: &mut Self, _, cx| {
                    p.notice = None;
                    cx.notify();
                },
            ));
            if let Some(d) = details {
                n = n.details(d);
            }
            body = body.child(n);
        }
        body = body.children(
            self.data
                .problems("budget-read-error", "Could not load the budget."),
        );
        body = body.child(self.content(w, cx));
        div()
            .id("budgets")
            .key_context(PERIOD)
            .track_focus(&self.focus)
            .on_action(cx.listener(|p, _: &PrevPeriod, _, cx| p.step(-1, cx)))
            .on_action(cx.listener(|p, _: &NextPeriod, _, cx| p.step(1, cx)))
            .on_action(cx.listener(|p, _: &AddItem, w, cx| p.open_new(None, w, cx)))
            .size_full()
            .flex()
            .bg(hsla(t.surface))
            .child(body)
            .children(self.form_sheet(w, cx))
            .children(self.menu.as_ref().map(|m| {
                m.render(
                    w,
                    cx,
                    |p: &mut Self, e, w, cx| p.choose(e, w, cx),
                    |p, w, cx| p.close_menu(w, cx),
                    |p| p.menu.as_mut(),
                )
            }))
            .children(self.question.as_ref().map(|q| {
                Confirm::new("budget-confirm", q.words.clone())
                    .action(q.action, q.destructive)
                    .cancel_focus(&self.question_cancel)
                    .on_answer(cx, |p, yes, w, cx| p.answered(yes, w, cx))
                    .render(cx)
            }))
    }
}

impl BudgetsPage {
    /// `words` while read `key` is awaited; nothing once it failed (its notice says so).
    fn loading(&self, key: &str, words: &'static str, cx: &App) -> gpui::AnyElement {
        if self.data.error(key).is_some() {
            return div().into_any_element();
        }
        note(words, cx)
            .debug_selector(|| format!("loading-{key}"))
            .into_any_element()
    }

    /// What is under the header: the empty state, or the period, figures and table.
    fn content(&mut self, w: &mut Window, cx: &mut Context<Self>) -> gpui::AnyElement {
        let t = tokens(cx);
        if self.data.get("budgets").is_null() {
            return self.loading("budgets", "Loading budgets…", cx);
        }
        if list(self.data.get("budgets")).is_empty() {
            return self.empty_state(cx).into_any_element();
        }
        let detail = self.data.get("detail").clone();
        if detail.is_null() || self.view().is_none() {
            return self.loading("detail", "Loading the budget…", cx);
        }
        let mut out = div().flex().flex_col().gap_3();
        out = out.child(self.period_bar(&detail, cx));
        let starts = txt(&detail, "starts_on");
        if let Some(m) = self.month
            && !self.year
            && m.format("%Y-%m").to_string().as_str() < starts.get(..7).unwrap_or("")
        {
            out = out.child(note(
                format!("This budget starts in {}.", model::month_label(starts)),
                cx,
            ));
        }
        let status = self.data.get("status").clone();
        if status.is_null() {
            return out
                .child(self.loading("status", "Loading the budget…", cx))
                .into_any_element();
        }
        out = out.child(self.figures(&status, cx));
        for warning in list(&status["warnings"]) {
            out = out.child(Notice::warning(
                format!("budget-warning-{}", txt(warning, "category")),
                format!(
                    "The lines under {} add up to {}, more than its {}.",
                    self.name(txt(warning, "category")),
                    money(&warning["allocated"]),
                    money(&warning["budget"])
                ),
            ));
        }
        if detail["archived_at"].is_null() {
            out = out.child(self.apply_bar(&detail, cx));
        }
        out = out.child(table::render(self, &status, w, cx));
        out = out.child(div().text_xs().text_color(hsla(t.text_secondary)).child(
            "Bar: spent against the budget; a red bar has passed it, and the mark shows \
                     where the budget ends. Enter on a row edits its amount; Enter saves and \
                     moves down, Esc cancels.",
        ));
        let adj = &status["balance_adjustments"];
        if let Some(n) = adj["transaction_count"].as_i64().filter(|n| *n > 0) {
            out = out.child(note(
                format!(
                    "Balance adjustments, never spending and in no line or total: {} ({})",
                    money(&adj["total"]),
                    values::plural(n, "transaction", "transactions")
                ),
                cx,
            ));
        }
        out = out.child(self.outside(&status, cx));
        out.into_any_element()
    }

    fn empty_state(&self, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        ui::surface(cx)
            .id("budgets-empty")
            .max_w(rems(48.))
            .child(
                ui::heading("budgets-empty-title", 2, "No budgets yet")
                    .font_weight(gpui::FontWeight::SEMIBOLD),
            )
            .child(
                "A budget sets a monthly or yearly target for the categories you choose, and \
                 shows how your actual spending and income compare. It only tracks: it never \
                 moves money.",
            )
            .child(note(
                "Your agent can also build one with you from your spending history: ask it to \
                 propose a budget.",
                cx,
            ))
            .child(
                row()
                    .child(
                        controls::button("budgets-empty-new", "New budget…", Kind::Main)
                            .on_press(ui::pressed(cx, |p, w, cx| p.open_new(None, w, cx))),
                    )
                    .when(!self.archived, |r| {
                        r.child(
                            controls::button(
                                "budgets-empty-archived",
                                "Show archived budgets",
                                Kind::Quiet,
                            )
                            .on_press(ui::pressed(cx, |p, _, cx| {
                                p.archived = true;
                                p.reload(cx);
                            })),
                        )
                    }),
            )
    }

    fn period_bar(&self, detail: &Value, cx: &mut Context<Self>) -> gpui::Div {
        let unit = if self.year { "year" } else { "month" };
        let started = match detail["notes"].as_str().filter(|n| !n.is_empty()) {
            Some(n) => format!(
                "Started {} · {n}",
                model::month_label(txt(detail, "starts_on"))
            ),
            None => format!("Started {}", model::month_label(txt(detail, "starts_on"))),
        };
        row()
            .justify_between()
            .child(
                row()
                    .child(controls::segmented(
                        "budget-view",
                        &[(false, "Month"), (true, "Year")],
                        self.year,
                        controls::chosen(cx, |p: &mut Self, year, _, cx| p.set_year(year, cx)),
                    ))
                    .child(
                        controls::button("previous-budget-period", "‹", Kind::Quiet)
                            .accessibility_label(format!("Previous {unit}"))
                            .tooltip(format!("Previous {unit} ([)"))
                            .on_press(ui::pressed(cx, |p, _, cx| p.step(-1, cx))),
                    )
                    .child(
                        ui::heading("budget-period", 2, self.period_name())
                            .text_lg()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .min_w(rems(9.))
                            .text_center(),
                    )
                    .child(
                        controls::button("next-budget-period", "›", Kind::Quiet)
                            .accessibility_label(format!("Next {unit}"))
                            .tooltip(format!("Next {unit} (])"))
                            .on_press(ui::pressed(cx, |p, _, cx| p.step(1, cx))),
                    )
                    .when(!self.is_current(), |r| {
                        r.child(
                            controls::button(
                                "current-budget-period",
                                format!("This {unit}"),
                                Kind::Standard,
                            )
                            .on_press(ui::pressed(cx, |p, _, cx| {
                                p.month = p.today;
                                p.editing = None;
                                p.report(cx);
                            })),
                        )
                    }),
            )
            .child(note(started, cx).text_xs())
    }

    /// The web's summary strip: Spent, Income (when the budget has income lines), Scheduled
    /// bills to come (when paced), and Left to spend or Over budget.
    fn figures(&self, status: &Value, cx: &mut Context<Self>) -> gpui::Div {
        let expense = &status["totals"]["expense"];
        let income = &status["totals"]["income"];
        let has_income = list(&status["lines"]).iter().any(|l| l["kind"] == "income");
        let paced = status["paced"] == true;
        let left = expense["left"].as_str().unwrap_or("0");
        let over = values::sign(left) < 0;
        let hint = match (
            expense["per_day"].as_str(),
            expense["days_remaining"].as_i64(),
        ) {
            (Some(per_day), Some(days)) => format!(
                "{} a day for {}",
                values::money(Some(per_day), "USD"),
                values::plural(days, "day", "days")
            ),
            _ if paced => "budget less spent and bills to come".into(),
            _ => "budget less spent".into(),
        };
        let unit = if self.year { "year" } else { "month" };
        let negative = tokens(cx).negative;
        row()
            .flex_shrink_0()
            .child(ui::metric(
                "Spent",
                money(&expense["actual"]),
                format!("of {} budgeted", money(&expense["budget"])),
                cx,
            ))
            .when(has_income, |r| {
                r.child(ui::metric(
                    "Income",
                    money(&income["actual"]),
                    format!("of {} planned", money(&income["budget"])),
                    cx,
                ))
            })
            .when(paced, |r| {
                r.child(ui::metric(
                    "Scheduled bills to come",
                    money(&expense["scheduled_remaining"]),
                    format!("from scheduled transactions, this {unit}"),
                    cx,
                ))
            })
            .child(
                ui::metric(
                    if over { "Over budget" } else { "Left to spend" },
                    values::money(Some(left.trim_start_matches('-')), "USD"),
                    hint,
                    cx,
                )
                .id("budget-left")
                .when(over, |d| d.text_color(hsla(negative))),
            )
    }

    /// "Changes apply from" this period or the budget's start, its sentence, and Add a
    /// category….
    fn apply_bar(&self, detail: &Value, cx: &mut Context<Self>) -> gpui::Div {
        let starts = txt(detail, "starts_on");
        let start_words = model::month_label(starts);
        let current_label = self
            .view()
            .and_then(|v| {
                (!self.is_current())
                    .then(|| v.effective("monthly"))
                    .flatten()
            })
            .map(|d| model::month_label(&d))
            .unwrap_or_else(|| "This month".into());
        let from_start_label = format!("The budget's start ({start_words})");
        let sentence = if self.from_start {
            "Edits rewrite the budget for every month since it started.".to_string()
        } else if self.is_current() {
            let today = model::month_label(&self.ledger_day);
            format!(
                "Edits count from {today} (a yearly line from {}); earlier months keep their budget.",
                self.ledger_day.get(..4).unwrap_or("")
            )
        } else {
            let year = self
                .view()
                .and_then(|v| v.effective("yearly"))
                .and_then(|d| d.get(..4).map(String::from))
                .unwrap_or_default();
            format!(
                "Edits count from {current_label} (a yearly line from {year}), and amounts show \
                 what was in effect then; earlier months keep their budget."
            )
        };
        let t = tokens(cx);
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                row()
                    .justify_between()
                    .child(
                        row()
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(hsla(t.text_secondary))
                                    .child("Changes apply from"),
                            )
                            .child(controls::segmented(
                                "budget-apply",
                                &[
                                    (false, current_label.as_str()),
                                    (true, from_start_label.as_str()),
                                ],
                                self.from_start,
                                controls::chosen(cx, |p: &mut Self, start, _, cx| {
                                    p.from_start = start;
                                    cx.notify();
                                }),
                            )),
                    )
                    .child(ui::tagged(
                        "add-category",
                        controls::button("add-category", "Add a category…", Kind::Standard)
                            .on_press(ui::pressed(cx, |p, w, cx| p.open_add(w, cx))),
                    )),
            )
            .child(note(sentence, cx).text_xs())
    }

    /// The spending outside the budget: its total and each category, as the web lists it.
    fn outside(&self, status: &Value, cx: &mut Context<Self>) -> gpui::AnyElement {
        let outside = &status["unbudgeted"];
        let categories = list(&outside["categories"]);
        if categories.is_empty() {
            return div().into_any_element();
        }
        let t = tokens(cx);
        let mut facts = div().flex().flex_wrap().gap_x_4().gap_y_1().text_sm();
        for item in categories {
            facts = facts.child(format!(
                "{} {}",
                self.name(txt(item, "category")),
                money(&item["actual"])
            ));
        }
        let more = outside["category_count"].as_u64().unwrap_or(0) as usize;
        if more > categories.len() {
            facts = facts.child(
                div()
                    .text_color(hsla(t.text_secondary))
                    .child(format!("and {} more", more - categories.len())),
            );
        }
        ui::surface(cx)
            .id("budget-outside")
            .child(
                row()
                    .child(
                        ui::heading("outside-budget", 2, "Outside the budget")
                            .font_weight(gpui::FontWeight::SEMIBOLD),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(hsla(t.text_secondary))
                            .child(format!(
                                "· {} · these do not reduce the amounts above",
                                money(&outside["total"])
                            )),
                    ),
            )
            .child(facts)
            .into_any_element()
    }
}

/// The keys the table answers, on its element.
fn table_keys(
    el: gpui::Stateful<gpui::Div>,
    cx: &mut Context<BudgetsPage>,
) -> gpui::Stateful<gpui::Div> {
    el.on_action(cx.listener(|p, _: &SelectNext, _, cx| p.move_focus(1, None, cx)))
        .on_action(cx.listener(|p, _: &SelectPrev, _, cx| p.move_focus(-1, None, cx)))
        .on_action(cx.listener(|p, _: &SelectFirst, _, cx| p.move_focus(0, Some(false), cx)))
        .on_action(cx.listener(|p, _: &SelectLast, _, cx| p.move_focus(0, Some(true), cx)))
        .on_action(cx.listener(|p, _: &SelectPageDown, _, cx| p.move_focus(10, None, cx)))
        .on_action(cx.listener(|p, _: &SelectPageUp, _, cx| p.move_focus(-10, None, cx)))
        .on_action(cx.listener(|p, _: &OpenItem, w, cx| {
            // Enter edits the focused line's amount; in the field it saves and moves down.
            let just_saved = p
                .saved_at
                .is_some_and(|t| t.elapsed() < std::time::Duration::from_millis(300));
            if p.editing.is_some() {
                p.save_cell(w, cx)
            } else if !just_saved {
                p.start_edit(None, w, cx)
            }
        }))
        .on_action(cx.listener(|p, _: &EditItem, w, cx| p.start_edit(None, w, cx)))
        .on_action(cx.listener(|p, _: &OpenMenu, w, cx| {
            if let Some(c) = p.focused.clone().filter(|c| !c.starts_with("rest:")) {
                p.open_line_menu(c, None, w, cx);
            }
        }))
}

/// Esc in the amount's cell cancels the edit (Enter is the list's: [`table_keys`]).
fn cell_keys(el: gpui::Div, cx: &mut Context<BudgetsPage>) -> gpui::Div {
    el.on_action(cx.listener(|p, _: &Dismiss, w, cx| {
        cx.stop_propagation();
        p.cancel_edit(w, cx);
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use crate::live::{self, LiveEvent};
    use crate::net::NetError;
    use serde_json::json;
    use std::sync::Arc;

    /// A budgets page whose reads go through a live socket (issue #173).
    fn open(cx: &mut gpui::TestAppContext) -> (Entity<BudgetsPage>, &mut gpui::VisualTestContext) {
        let state = cx.update(|cx| {
            gpui_component::init(cx);
            crate::appearance::init(false, false, cx);
            live::init(cx);
            drop(live::stand_in(live::driver::State::Open, cx));
            let backend = Arc::new(crate::agent::fake::FakeServer::new());
            let source = reads::LiveReads::new(backend, cx);
            reads::set_source(Rc::new(source), cx);
            cx.new(|_| AppState::new(Config::default()))
        });
        cx.add_window_view(move |w, cx| BudgetsPage::new(state.clone(), w, cx))
    }

    fn all_reads(vcx: &mut gpui::VisualTestContext) -> Vec<(String, String)> {
        vcx.update(|_, cx| live::wanted(cx))
    }

    #[gpui::test]
    fn an_unreachable_server_is_said_once_until_the_answer_comes(cx: &mut gpui::TestAppContext) {
        let (page, vcx) = open(cx);
        let hub = vcx.update(|_, cx| live::hub(cx));
        assert!(vcx.debug_bounds("loading-budgets").is_some());
        for (id, _) in all_reads(vcx) {
            let error = NetError::Unreachable("it took too long".into());
            hub.update(vcx, |_, cx| cx.emit(LiveEvent::Failed { id, error }));
        }
        vcx.run_until_parked();
        assert!(vcx.debug_bounds("budget-read-error-0").is_some());
        assert!(vcx.debug_bounds("budget-read-error-1").is_none());
        assert!(vcx.debug_bounds("loading-budgets").is_none());
        page.read_with(vcx, |p, _| {
            assert!(matches!(
                p.data.error("budgets"),
                Some(NetError::Unreachable(_))
            ));
        });

        for (id, path) in all_reads(vcx) {
            let body = Arc::new(match path.as_str() {
                "/budgets" => json!([]),
                "/clock" => json!({"ledger_today": "2026-12-28"}),
                _ => json!({}),
            });
            hub.update(vcx, |_, cx| {
                cx.emit(LiveEvent::Answer {
                    id,
                    status: 200,
                    body,
                    first: true,
                })
            });
        }
        vcx.run_until_parked();
        assert!(vcx.debug_bounds("budget-read-error-0").is_none());
        page.read_with(vcx, |p, _| assert!(p.data.error("budgets").is_none()));
    }
}
