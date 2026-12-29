//! Native investment and holding pages. The active tab owns one REST read and
//! subscription. Writes require an explicit submit, including after a CSV preview.
mod allocation;
mod data;
mod holding;
mod holdings;
mod import;
mod lots;
mod menus;
mod model;
mod performance;
mod positions;
mod positions_view;
mod render;
mod sell;
mod tax;
mod vesting;
mod words;
use crate::charts::investments::InvestmentPlot;
#[cfg(test)]
mod tests;

use crate::{
    live::{self, LiveEvent},
    nav::Route,
    pages::Page,
    shell::{
        self,
        agent_panel::{self, Anchor},
        state::AppState,
    },
};
use gpui::{App, Context, Entity, FocusHandle, Focusable, Window, prelude::*};
use gpui_component::input::InputState;
use model::{Columns, Form, Tab, View, account, segment, symbol};
use render::rows;
use reqwest::Method;
use serde_json::{Value, json};

struct Editor {
    form: Form,
    inputs: Vec<Entity<InputState>>,
    columns: Vec<String>,
    candidates: Value,
    /// The sheet's fields by key (the position forms, Record price, the plan name).
    fields: std::collections::BTreeMap<&'static str, Entity<InputState>>,
    dates: std::collections::BTreeMap<&'static str, Entity<crate::kit::date_field::DateField>>,
    choices: std::collections::BTreeMap<&'static str, crate::kit::field::Choice>,
    checks: std::collections::BTreeSet<&'static str>,
    /// A buy's captured lot: `Some("")` a new lot, `None` not chosen yet.
    link_lot: Option<String>,
    lot_choice: Option<crate::kit::field::Choice>,
    /// The failed save's message, shown in the sheet.
    error: Option<String>,
}
/// A tab's answer, the ledger's today when it was read, and the path and query it was read by.
type TabRead = (Value, String, String, Vec<(String, String)>);
struct LotDestination {
    account_id: String,
    account_name: String,
    symbol: String,
}

/// The holding page's own view: its lots, vests and the sections opened from its menus.
#[derive(Default)]
struct HoldingView {
    show_closed: bool,
    lot_cursor: Vec<String>,
    /// The focused row of the lots table and of the vest table.
    lot_row: usize,
    /// The lot whose details are open beside the table.
    lot_open: Option<String>,
    /// Fully vested awards whose schedule the person opened.
    schedules: std::collections::HashSet<String>,
    events: bool,
    positions: bool,
}

/// The holdings table's view: the focused row and the holdings opened to their lots.
#[derive(Default)]
struct TableView {
    focused: usize,
    open: std::collections::HashSet<String>,
    /// The column the holdings are sorted by and whether descending; none is the server's
    /// order (by value).
    sort: Option<(&'static str, bool)>,
}

#[derive(Default)]
struct Presentation {
    collapsed: std::collections::HashSet<String>,
    daily: Option<usize>,
}

pub struct InvestmentsPage {
    presentation: Presentation,
    reads: data::Reads,
    holding: HoldingView,
    table: TableView,
    /// The focus of the holdings table, the lots table and the vest table.
    table_focus: FocusHandle,
    lots_focus: FocusHandle,
    vest_focus: FocusHandle,
    /// The menu open on a row or a header button.
    menu: Option<crate::kit::menu::Menu<menus::Entry>>,
    /// Where the person types to find a holding.
    find: Entity<InputState>,
    as_of: Entity<crate::kit::date_field::DateField>,
    sheet_focus: FocusHandle,
    sheet_return: crate::kit::sheet::Return,
    sheet_scroll: gpui::ScrollHandle,
    /// The question a destructive menu item asks before it acts.
    confirm: Option<menus::Confirm>,
    confirm_focus: FocusHandle,
    /// The view `data` was read for, and whether a newer read of it is on its way.
    shown: Option<Tab>,
    stale: bool,
    places: menus::Places,
    import: Option<import::Import>,
    /// Tax, Performance, Allocation and What if I sell (`tax.rs`, `performance.rs`,
    /// `allocation.rs`, `sell.rs`).
    tax: tax::TaxState,
    perf: performance::PerfState,
    alloc: allocation::AllocState,
    sell: Option<sell::SellSheet>,
    lot_destination: Option<LotDestination>,
    state: Entity<AppState>,
    focus: FocusHandle,
    route: Route,
    view: View,
    subscription: Option<live::Subscription>,
    generation: u64,
    /// [`live::opened`] as the tab's read started, and the next try of one that could not reach
    /// the server.
    began: u64,
    retry: Option<gpui::Task<()>>,
    grant: std::sync::Weak<crate::grant::Grant>,
    data: Option<Value>,
    error: Option<String>,
    editor: Option<Editor>,
    busy: bool,
    notice: Option<String>,
    estimate: Option<Value>,
    column_sets: Columns,
    active_columns: String,
    page: usize,
    scroll: gpui::ScrollHandle,
    plot: Option<Entity<InvestmentPlot>>,
    hero: Option<live::Subscription>,
    today: String,
    summary: Value,
    history: Value,
    summary_updates: Option<live::Subscription>,
    history_updates: Option<live::Subscription>,
    captures: Value,
    capture_updates: Option<live::Subscription>,
    /// Drawn inside a brokerage account's page under its tabs (`embed`): no page header and no
    /// tabs of its own (the account page's tabs stand for them), so a tab shows its toolbar and
    /// its table under the account's own header and balance chart.
    embedded: bool,
}

/// The parts of a brokerage account's page that are Investments views scoped to the account
/// (the web's `AccountRegister.tsx` tabs; the Register tab is the account page's own).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AccountTab {
    Holdings,
    Performance,
    Allocation,
    Tax,
    Positions,
    Vesting,
    Realized,
}

impl InvestmentsPage {
    /// Draw this page inside a brokerage account's page, on `tab`.
    pub fn embed(&mut self, tab: AccountTab, cx: &mut Context<Self>) {
        self.embedded = true;
        let tab = match tab {
            AccountTab::Holdings => Tab::Holdings,
            AccountTab::Performance => Tab::Performance,
            AccountTab::Allocation => Tab::Allocation,
            AccountTab::Tax => Tab::Tax,
            AccountTab::Positions => Tab::Positions,
            AccountTab::Vesting => Tab::Vesting,
            AccountTab::Realized => Tab::Realized,
        };
        if self.view.tab != tab {
            self.view.tab = tab;
            self.change(cx);
        }
        cx.notify();
    }

    pub fn new(
        state: Entity<AppState>,
        route: Route,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut column_sets = model::preset_columns();
        let dir = state.read(cx).config.config_dir.clone();
        if let Some(dir) = &dir
            && let Ok(bytes) = std::fs::read(dir.join("investment-columns.json"))
            && let Ok(saved) = serde_json::from_slice::<Columns>(&bytes)
        {
            for (name, columns) in saved {
                if model::SET_SIZE.contains(&columns.len())
                    && columns
                        .iter()
                        .all(|key| !model::column_title(key).is_empty())
                {
                    column_sets.entry(name).or_insert(columns);
                }
            }
        }
        let remembered = dir
            .as_deref()
            .and_then(data::Remembered::load)
            .unwrap_or_default();
        let find = cx.new(|cx| InputState::new(window, cx).placeholder("Find a holding"));
        cx.subscribe(
            &find,
            |this, _, ev: &gpui_component::input::InputEvent, cx| {
                if let gpui_component::input::InputEvent::Change = ev {
                    this.table.focused = 0;
                    cx.notify();
                }
            },
        )
        .detach();
        let as_of =
            cx.new(|cx| crate::kit::date_field::DateField::new("As of", None, "", window, cx));
        cx.subscribe(
            &as_of,
            |this, _, ev: &crate::kit::date_field::DateFieldEvent, cx| {
                let crate::kit::date_field::DateFieldEvent::Changed(day) = ev;
                this.view.end = day.clone().unwrap_or_default();
                this.change(cx);
            },
        )
        .detach();
        cx.observe(&state, |this, state, cx| {
            let grant = state
                .read(cx)
                .api
                .as_ref()
                .map(std::sync::Arc::downgrade)
                .unwrap_or_default();
            // A new pairing may arrive without an intervening signed-out render.
            if !this.grant.ptr_eq(&grant) {
                this.grant = grant;
                this.reset();
                this.busy = false;
                this.presentation = Presentation::default();
                this.view = Self::initial();
                this.load(cx);
            }
        })
        .detach();
        cx.subscribe(&live::hub(cx), |this, _, event: &LiveEvent, cx| {
            // The cards read `live::waiting_words`.
            if let LiveEvent::Failed { .. } = event {
                cx.notify();
            }
            if let LiveEvent::Answer {
                id,
                status: 200,
                body,
                ..
            } = event
            {
                if this.subscription.as_ref().is_some_and(|s| s.id() == id) {
                    this.accept(body.as_ref().clone(), cx);
                } else if this.summary_updates.as_ref().is_some_and(|s| s.id() == id) {
                    this.summary = body.as_ref().clone();
                    this.pick_position();
                } else if this.history_updates.as_ref().is_some_and(|s| s.id() == id) {
                    this.history = body.as_ref().clone();
                    this.pick_position();
                } else if this.capture_updates.as_ref().is_some_and(|s| s.id() == id) {
                    this.captures = body.as_ref().clone();
                } else if this.analysis_answer(id, body, cx) {
                } else if this.hero.as_ref().is_some_and(|s| s.id() == id) {
                    this.plot = InvestmentPlot::new(body, this.currency(cx), false)
                        .map(|plot| cx.new(|_| plot));
                } else {
                    return;
                }
                cx.notify();
            }
        })
        .detach();
        let grant = state
            .read(cx)
            .api
            .as_ref()
            .map(std::sync::Arc::downgrade)
            .unwrap_or_default();
        let mut this = Self {
            presentation: Presentation::default(),
            reads: data::Reads::default(),
            holding: HoldingView::default(),
            table: TableView::default(),
            table_focus: cx.focus_handle().tab_stop(true),
            lots_focus: cx.focus_handle().tab_stop(true),
            vest_focus: cx.focus_handle().tab_stop(true),
            menu: None,
            find,
            as_of,
            sheet_focus: cx.focus_handle(),
            sheet_return: Default::default(),
            sheet_scroll: gpui::ScrollHandle::new(),
            confirm: None,
            confirm_focus: cx.focus_handle(),
            shown: None,
            stale: false,
            places: Default::default(),
            import: None,
            tax: tax::TaxState::new(cx),
            perf: performance::PerfState::new(cx),
            alloc: allocation::AllocState::new(cx),
            sell: None,
            lot_destination: None,
            state,
            route,
            focus: cx.focus_handle(),
            view: Self::remembered(remembered.clone()),
            subscription: None,
            generation: 0,
            began: 0,
            retry: None,
            grant,
            data: None,
            error: None,
            editor: None,
            busy: false,
            notice: None,
            estimate: None,
            column_sets,
            active_columns: "Simple".to_owned(),
            page: 0,
            scroll: gpui::ScrollHandle::new(),
            plot: None,
            hero: None,
            today: String::new(),
            summary: Value::Null,
            history: Value::Null,
            summary_updates: None,
            history_updates: None,
            captures: Value::Null,
            capture_updates: None,
            embedded: false,
        };
        if column_sets_has(&this.column_sets, &remembered.columns) {
            this.active_columns = remembered.columns;
        }
        this.load(cx);
        this
    }
    /// The view the person left (scope, grouping, period), else the first visit's.
    fn remembered(saved: data::Remembered) -> View {
        let mut view = Self::initial();
        if matches!(
            saved.scope.as_str(),
            "" | "brokerage" | "retirement" | "other"
        ) {
            view.group = saved.scope;
        }
        if matches!(
            saved.grouping.as_str(),
            "account" | "holding" | "tax_treatment" | "asset_class"
        ) {
            view.grouping = saved.grouping;
        }
        if data::PERIODS.iter().any(|(k, _)| *k == saved.period) {
            view.period = saved.period;
        }
        view
    }
    fn initial() -> View {
        View {
            period: "1y".into(),
            grouping: "account".into(),
            ..View::default()
        }
    }
    // Match the web client's portfolio currency default, while retaining
    // the account currency for a scoped report or holding.
    fn currency(&self, cx: &App) -> String {
        account(&self.route)
            .and_then(|id| self.state.read(cx).session.account(id))
            .map(|a| a.currency.clone())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "USD".into())
    }
    fn reset(&mut self) {
        self.lot_destination = None;
        self.editor = None;
        self.estimate = None;
        self.import = None;
        self.notice = None;
        self.error = None;
        self.sell = None;
        self.alloc.sheet = None;
    }
    fn change(&mut self, cx: &mut Context<Self>) {
        self.reset();
        self.view.cursor.clear();
        self.load(cx)
    }
    fn pick_position(&mut self) {
        if let Some(ticker) = symbol(&self.route) {
            let line = self
                .data
                .as_ref()
                .and_then(|v| positions::holding(&v["accounts"][0], ticker));
            self.view.position = positions::preferred(&self.history)
                .and_then(|p| p["id"].as_str())
                .or_else(|| {
                    positions::holding(&self.summary, ticker)
                        .or(line)
                        .and_then(|v| v["position_id"].as_str())
                })
                .unwrap_or_default()
                .to_string();
        }
    }
    fn accept(&mut self, answer: Value, cx: &mut Context<Self>) {
        self.shown = Some(self.view.tab);
        self.stale = false;
        if self.view.tab == Tab::Holdings {
            self.data = Some(answer);
            self.pick_position()
        } else {
            self.plot = InvestmentPlot::new(
                &answer,
                self.currency(cx),
                self.view.tab == Tab::Performance,
            )
            .map(|plot| cx.new(|_| plot));
            self.data = Some(answer)
        }
    }
    /// The server may be back: read the tab again. The message stays until the answer is here.
    fn read_again(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            // A write is under way, and a new read would drop its answer.
            self.retry = Some(live::once_back(cx, live::opened(cx), Self::read_again));
            return;
        }
        self.perf.read_again();
        let error = self.error.take();
        self.load(cx);
        self.error = error;
    }
    fn load(&mut self, cx: &mut Context<Self>) {
        self.began = live::opened(cx);
        self.retry = None;
        self.generation += 1;
        let generation = self.generation;
        self.page = 0;
        self.presentation.daily = None;
        // Another read of the same view keeps what is on screen, dimmed, until it answers
        // (§17.4 Feedback); another view starts at its top.
        let again = self.shown == Some(self.view.tab) && self.data.is_some();
        self.stale = again;
        if !again {
            self.scroll.set_offset(Default::default());
            self.plot = None;
            self.data = None;
        }
        self.hero = None;
        self.today.clear();
        self.summary = Value::Null;
        self.history = Value::Null;
        self.summary_updates = None;
        self.history_updates = None;
        self.captures = Value::Null;
        self.capture_updates = None;
        self.subscription = None;
        self.error = None;
        self.tax.clear();
        cx.notify();
        self.reads.clear();
        self.menu = None;
        if matches!(self.view.tab, Tab::Holdings | Tab::Positions | Tab::Vesting)
            || matches!(self.route, Route::Holding { .. })
        {
            self.remember(cx);
            self.load_holdings(cx);
            return;
        }
        let Some(api) = self.state.read(cx).api.clone() else {
            return;
        };
        self.analysis_load(cx);
        let (path, mut pairs) = self.view.query(&self.route);
        let needs_year = self.view.tab == Tab::Realized && self.view.year.is_empty();
        let clock = needs_year || self.view.tab == Tab::Positions;
        let rx = crate::net::spawn(async move {
            let mut today = String::new();
            if clock {
                match api.get_json::<Value>("/clock").await {
                    Ok(answer) => {
                        today = answer["ledger_today"]
                            .as_str()
                            .unwrap_or_default()
                            .to_string()
                    }
                    Err(crate::net::NetError::Status(_, _)) if !needs_year => {}
                    Err(e) => return Err(e),
                }
            }
            if needs_year {
                let year = today.get(..4).ok_or_else(|| {
                    crate::net::NetError::Other("Choose a year to read realized gains.".into())
                })?;
                pairs.push(("year".into(), year.into()))
            }
            let suffix = url::form_urlencoded::Serializer::new(String::new())
                .extend_pairs(&pairs)
                .finish();
            let url = if suffix.is_empty() {
                path.clone()
            } else {
                format!("{path}?{suffix}")
            };
            let data = api.get_json::<Value>(&url).await?;
            Ok((data, today, path, pairs))
        });
        cx.spawn(async move |this, cx| {
            let answer = rx
                .recv()
                .await
                .unwrap_or_else(|e| Err(crate::net::NetError::Other(e.to_string())));
            this.update(cx, |this, cx| {
                if generation != this.generation {
                    return;
                }
                this.tab_landed(answer, cx);
            })
            .ok();
        })
        .detach();
    }
    /// The tab's read is done.
    fn tab_landed(&mut self, answer: crate::net::NetResult<TabRead>, cx: &mut Context<Self>) {
        match answer {
            Ok((v, today, path, pairs)) => {
                self.error = None;
                self.today = today;
                let query = live::protocol::query(
                    &pairs
                        .iter()
                        .map(|(k, v)| (k.as_str(), v.as_str()))
                        .collect::<Vec<_>>(),
                );
                self.accept(v, cx);
                self.subscription = Some(live::subscribe(cx, "investments", &path, query));
            }
            Err(e) => {
                let lost = matches!(e, crate::net::NetError::Unreachable(_));
                if lost {
                    self.retry = Some(live::once_back(cx, self.began, Self::read_again));
                }
                // An outage that is over by now is read past, not told.
                if !lost || !live::is_back(self.began, cx) {
                    self.error = Some(crate::kit::notice::read_failure(&e));
                }
                self.state.update(cx, |s, cx| s.request_failed(&e, cx));
            }
        }
        cx.notify();
    }
    fn edit(&mut self, form: Form, window: &mut Window, cx: &mut Context<Self>) {
        // What if I sell, Classify and the target mix open their own sheets (`sell.rs`,
        // `allocation.rs`).
        if self.analysis_form(&form, window, cx) {
            return;
        }
        self.reset();
        self.sheet_return.remember(window, cx);
        if self.open_form(form.clone(), window, cx) {
            return;
        }
        self.scroll.set_offset(Default::default());
        let initial = match &form {
            Form::Range => vec![
                self.view.start.clone(),
                self.view.end.clone(),
                self.view.benchmark.clone(),
            ],
            Form::Year => vec![self.view.year.clone()],
            Form::Columns if !model::preset_columns().contains_key(&self.active_columns) => {
                vec![self.active_columns.clone()]
            }
            Form::Plan(path) => vec![
                self.data
                    .as_ref()
                    .and_then(|v| {
                        let item = if path.starts_with("/awards/") {
                            v["awards"]
                                .as_array()?
                                .iter()
                                .find(|a| a["id"].as_str().is_some_and(|id| path.ends_with(id)))?
                        } else {
                            v
                        };
                        item["plan"].as_str()
                    })
                    .unwrap_or_default()
                    .to_string(),
            ],
            Form::Target => model::CLASSES
                .iter()
                .map(|k| {
                    self.data
                        .as_ref()
                        .and_then(|v| v["target"]["mix"][*k].as_str())
                        .unwrap_or_default()
                        .to_string()
                })
                .collect(),
            _ => vec![],
        };
        let inputs = form
            .fields()
            .into_iter()
            .enumerate()
            .map(|(i, _)| {
                cx.new(|cx| {
                    let mut input = InputState::new(window, cx);
                    if let Some(v) = initial.get(i) {
                        input.set_value(v.clone(), window, cx);
                    }
                    input
                })
            })
            .collect::<Vec<_>>();
        if let Some(input) = inputs.first() {
            window.focus(&input.focus_handle(cx), cx);
        }
        self.editor = Some(Editor {
            candidates: Value::Null,
            form,
            inputs,
            columns: self.column_sets[&self.active_columns].clone(),
            fields: Default::default(),
            dates: Default::default(),
            choices: Default::default(),
            checks: Default::default(),
            link_lot: None,
            lot_choice: None,
            error: None,
        });
        cx.notify();
    }

    fn buy_candidates(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(api) = self.state.read(cx).api.clone() else {
            return;
        };
        self.busy = true;
        let generation = self.generation;
        let url = format!("/positions/{}/lots?status=all&limit=200", segment(id));
        let rx = crate::net::spawn(async move { api.get_json::<Value>(&url).await });
        cx.spawn(async move|this,cx|{
            let result=rx.recv().await.unwrap_or_else(|e|Err(crate::net::NetError::Other(e.to_string())));
            this.update(cx,|p,cx|{
                if generation!=p.generation{return}
                p.busy=false;
                if let Some(editor)=&mut p.editor{
                    match result{
                        Ok(v)=>editor.candidates=v,
                        Err(e)=>{
                            p.error=Some("Could not load captured lots. Enter a lot ID or broker reference if this purchase was already captured.".into());
                            p.state.update(cx,|s,cx|s.request_failed(&e,cx));
                        }
                    }
                }
                cx.notify();
            }).ok();
        }).detach();
    }

    fn export_sales(&mut self, year: u64, cx: &mut Context<Self>) {
        use super::export::{self, Outcome};
        let Some(api) = self.state.read(cx).api.clone() else {
            return;
        };
        let mut view = self.view.clone();
        view.tab = Tab::Sales;
        view.year = year.to_string();
        let (path, pairs) = view.query(&self.route);
        let suffix = url::form_urlencoded::Serializer::new(String::new())
            .extend_pairs(&pairs)
            .finish();
        let url = format!("{path}.csv?{suffix}");
        self.busy = true;
        self.error = None;
        self.notice = None;
        let generation = self.generation;
        export::start(
            api,
            url,
            &format!("purser-sales-{year}.csv"),
            cx,
            move |p| p.generation == generation,
            |p, outcome, cx| {
                p.busy = false;
                match outcome {
                    Outcome::Saved => p.notice = Some("Sales export saved.".into()),
                    Outcome::WriteFailed(msg) => p.error = Some(msg),
                    Outcome::RequestFailed(e) => {
                        p.error = Some("The server could not export these sales.".into());
                        p.state.update(cx, |s, cx| s.request_failed(&e, cx));
                    }
                    Outcome::Cancelled => {}
                }
            },
        );
    }
    fn submit(&mut self, clear: bool, cx: &mut Context<Self>) -> Result<(), String> {
        if let Some(done) = self.submit_form(cx) {
            return done;
        }
        let editor = self.editor.as_ref().ok_or("Choose an action.")?;
        let values = editor
            .inputs
            .iter()
            .map(|v| v.read(cx).value().trim().to_owned())
            .collect::<Vec<_>>();
        let (method, path, body) = match &editor.form {
            Form::Position(_) | Form::Price(_) | Form::Plan(_) | Form::Columns => {
                unreachable!("the sheet's forms submit in positions_view")
            }
            Form::Range => {
                if values[..2]
                    .iter()
                    .any(|v| !v.is_empty() && !crate::register::views::valid_day(v))
                {
                    return Err("Enter dates as YYYY-MM-DD.".into());
                }
                if !values[1].is_empty() && values[0] > values[1] {
                    return Err("The end date precedes the start date.".into());
                }
                if values[2].split(',').count() > 2 {
                    return Err("Choose up to two benchmarks.".into());
                }
                self.view.start = values[0].clone();
                self.view.end = values[1].clone();
                self.view.benchmark = values[2].clone();
                self.change(cx);
                return Ok(());
            }
            Form::Year => {
                if !values[0].is_empty() && !matches!(values[0].parse::<i32>(), Ok(1900..=9999)) {
                    return Err("Enter a year from 1900 to 9999.".into());
                }
                self.view.year = values[0].clone();
                self.change(cx);
                return Ok(());
            }
            Form::Target => (
                Method::PUT,
                "/investments/allocation/target".into(),
                model::mix_payload(&self.route, &self.view.group, None, &values, clear)?,
            ),
            Form::Classify(s) => (
                Method::PUT,
                "/investments/allocation/mix".into(),
                model::mix_payload(&self.route, "", Some(s), &values, clear)?,
            ),
            Form::Estimate(id) => (
                Method::POST,
                format!("/positions/{}/sell-estimate", segment(id)),
                model::estimate(&values)?,
            ),
            Form::Import => return Ok(()),
        };
        self.send(method, path, body, cx);
        Ok(())
    }
    fn persist_columns(&self, cx: &App) -> Result<(), String> {
        let Some(dir) = &self.state.read(cx).config.config_dir else {
            return Ok(());
        };
        let save = || -> std::io::Result<()> {
            std::fs::create_dir_all(dir)?;
            let tmp = dir.join("investment-columns.json.tmp");
            std::fs::write(&tmp, serde_json::to_vec(&self.column_sets)?)?;
            std::fs::rename(tmp, dir.join("investment-columns.json"))
        };
        save().map_err(|e| format!("Column sets will last for this session only. {e}"))
    }
    fn send(&mut self, method: Method, path: String, body: Value, cx: &mut Context<Self>) {
        let Some(api) = self.state.read(cx).api.clone() else {
            return;
        };
        let estimate = path.ends_with("/sell-estimate");
        let done = done_words(&method, &path, &body);
        let generation = self.generation;
        self.busy = true;
        self.error = None;
        let rx = crate::net::spawn(async move { api.send_json(method, &path, Some(&body)).await });
        cx.spawn(async move |this, cx| {
            let result = rx.recv().await;
            this.update(cx, |this, cx| {
                if generation != this.generation {
                    return;
                }
                this.busy = false;
                match result {
                    Ok(Ok(answer)) => {
                        this.reset();
                        if estimate {
                            this.estimate = Some(answer)
                        } else {
                            // A buy before a capture: the sales between took shares from no
                            // lot (the web's words, decision 167).
                            let stray = rows(&answer["unallocated_before_capture"]);
                            this.notice = Some(if stray.is_empty() {
                                done.to_string()
                            } else {
                                let days = stray
                                    .iter()
                                    .map(|d| crate::kit::values::date(d["occurred_on"].as_str().unwrap_or_default()))
                                    .collect::<Vec<_>>()
                                    .join(", ");
                                format!(
                                    "Recorded. {} sale(s) between this purchase and the capture day ({days}) took shares from no lot: reverse and record them again to take them from this lot.",
                                    stray.len()
                                )
                            });
                            crate::reads::refresh("/accounts", cx);
                            this.load(cx);
                        }
                    }
                    Ok(Err(e)) => {
                        let (sentence, _) = crate::kit::notice::error_sentence(&e);
                        match &mut this.editor {
                            Some(editor) => editor.error = Some(sentence),
                            None => this.error = Some(sentence),
                        }
                        this.state.update(cx, |s, cx| s.request_failed(&e, cx));
                    }
                    Err(e) => this.error = Some(e.to_string()),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
}

impl InvestmentsPage {
    /// What if I sell, Set a target and Export sales from the palette (or their actions):
    /// false where the page has no such thing, so the shell says where it works.
    fn palette_command(
        &mut self,
        id: crate::commands::CommandId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        use crate::commands::CommandId;
        match id {
            CommandId::WhatIfSell => {
                // On a holding's page, for its position; elsewhere with a choice of holdings.
                let position = symbol(&self.route)
                    .and_then(|_| positions::preferred(&self.history))
                    .and_then(|p| p["id"].as_str())
                    .map(str::to_owned);
                self.open_sell(position, window, cx);
            }
            CommandId::SetTarget if matches!(self.view.tab, Tab::Allocation | Tab::History) => {
                self.open_target(window, cx)
            }
            CommandId::ExportSales
                if matches!(
                    self.view.tab,
                    Tab::Tax | Tab::Sales | Tab::Unsold | Tab::Losses
                ) =>
            {
                let year = self.view.year.parse::<u64>().ok().or_else(|| {
                    self.data
                        .as_ref()
                        .and_then(|d| d["year"].as_u64())
                        .or_else(|| self.today.get(..4).and_then(|y| y.parse().ok()))
                });
                match year {
                    Some(y) => self.export_sales(y, cx),
                    None => return false,
                }
            }
            _ => return false,
        }
        cx.notify();
        true
    }
}

/// What a write did, said where the person is looking (§17.4 "Feedback").
fn done_words(method: &Method, path: &str, body: &Value) -> &'static str {
    match (body["kind"].as_str(), method) {
        (Some("buy"), _) => "Buy recorded.",
        (Some("set_quantity"), _) => "Share count recorded.",
        (Some("split"), _) => "Split recorded.",
        (Some("sell"), _) => "Sale recorded.",
        (Some("vest"), _) => "Vest recorded.",
        (Some("transfer_out"), _) => "Transfer recorded.",
        _ if body.get("closed") == Some(&json!(false)) => "Position reopened.",
        _ if body.get("name").is_some() && path.starts_with("/positions/") => "Position renamed.",
        _ if path.ends_with("/void") => "Closed lot voided.",
        _ if path.ends_with("/reverse") => "Event reversed.",
        _ if path == "/prices" => "Price recorded.",
        _ if body.get("closed") == Some(&json!(true)) => "Position closed.",
        _ if body.get("plan").is_some() => "Plan name saved.",
        (_, &Method::POST) if path.ends_with("/positions") => "Position added.",
        _ => "Saved.",
    }
}
fn column_sets_has(sets: &Columns, name: &str) -> bool {
    sets.contains_key(name)
}
impl Focusable for InvestmentsPage {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}
impl Page for InvestmentsPage {
    fn route(&self) -> Route {
        self.route.clone()
    }
    fn hints(&self) -> &'static [crate::commands::CommandId] {
        use crate::commands::CommandId::*;
        if matches!(self.view.tab, Tab::Holdings) || matches!(self.route, Route::Holding { .. }) {
            &[SelectNext, OpenItem, OpenMenu]
        } else {
            &[]
        }
    }
    fn draws_header(&self) -> bool {
        true
    }
    fn commands(&self) -> &'static [crate::commands::CommandId] {
        use crate::commands::CommandId::*;
        match (&self.route, self.view.tab) {
            (Route::Holding { .. }, _) => &[AddItem, OpenMenu, CopyRows, WhatIfSell],
            (_, Tab::Holdings) => &[Search, AddItem, OpenMenu, CopyRows, WhatIfSell],
            (_, Tab::Allocation | Tab::History) => &[SetTarget, WhatIfSell],
            (_, Tab::Tax | Tab::Sales | Tab::Unsold | Tab::Losses) => &[WhatIfSell, ExportSales],
            _ => &[WhatIfSell],
        }
    }
    fn add_label(&self) -> Option<&'static str> {
        self.entered_in_purser().then_some("Add position")
    }
    fn run_command(
        &mut self,
        id: crate::commands::CommandId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        use crate::commands::CommandId;
        match id {
            CommandId::AddItem if self.entered_in_purser() => {
                self.choose(menus::Entry::AddPosition, window, cx);
                true
            }
            CommandId::Search if !matches!(self.route, Route::Holding { .. }) => {
                let f = self.find.focus_handle(cx);
                window.focus(&f, cx);
                true
            }
            CommandId::WhatIfSell | CommandId::SetTarget | CommandId::ExportSales => {
                self.palette_command(id, window, cx)
            }
            _ => false,
        }
    }
    fn anchor(&self, window: &Window, cx: &App) -> Option<Anchor> {
        let state = self.state.read(cx);
        if (state.api.is_none() && !state.config.synthetic)
            || !self.focus.contains_focused(window, cx)
        {
            return None;
        }
        Some(
            self.analysis_anchor(window)
                .or_else(|| self.focused_anchor(window, cx))
                .unwrap_or_else(|| {
                    self.view
                        .agent_anchor(&self.route, self.data.as_ref(), &self.active_columns)
                }),
        )
    }
    fn save_view(&self, _window: &Window, _cx: &App) -> Option<crate::pages::ViewState> {
        Some(crate::pages::ViewState::new(Saved {
            view: self.view.clone(),
            columns: self.active_columns.clone(),
            table: self.table.focused,
            sort: self.table.sort,
            open: self.table.open.clone(),
            collapsed: self.presentation.collapsed.clone(),
            lot_row: self.holding.lot_row,
            show_closed: self.holding.show_closed,
            events: self.holding.events,
            positions: self.holding.positions,
            scroll: self.scroll.offset(),
            tax_view: self.tax.view,
            alloc_open: self.alloc.open.clone(),
            alloc_by_group: self.alloc.by_group,
            perf_custom: self.perf.custom,
        }))
    }
    fn restore_view(
        &mut self,
        view: crate::pages::ViewState,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(saved) = view.take::<Saved>() else {
            return;
        };
        self.view = saved.view;
        self.view.position.clear();
        if self.column_sets.contains_key(&saved.columns) {
            self.active_columns = saved.columns;
        }
        self.table.focused = saved.table;
        self.table.sort = saved.sort;
        self.table.open = saved.open;
        self.presentation.collapsed = saved.collapsed;
        self.holding.lot_row = saved.lot_row;
        self.holding.show_closed = saved.show_closed;
        self.holding.events = saved.events;
        self.holding.positions = saved.positions;
        self.tax.view = saved.tax_view;
        self.alloc.open = saved.alloc_open;
        self.alloc.by_group = saved.alloc_by_group;
        self.perf.custom = saved.perf_custom;
        self.load(cx);
        self.scroll.set_offset(saved.scroll);
    }
}

/// A holdings page's view for Back and Forward (§17.4 "Getting around").
struct Saved {
    view: View,
    columns: String,
    table: usize,
    sort: Option<(&'static str, bool)>,
    open: std::collections::HashSet<String>,
    collapsed: std::collections::HashSet<String>,
    lot_row: usize,
    show_closed: bool,
    events: bool,
    positions: bool,
    scroll: gpui::Point<gpui::Pixels>,
    /// The analysis views' own: Not sold yet's view, Allocation's open rows and grouping, a
    /// custom performance range.
    tax_view: tax::UnsoldView,
    alloc_open: std::collections::HashSet<String>,
    alloc_by_group: bool,
    perf_custom: bool,
}

impl View {
    /// Use the server's specific anchor when a tab names a single pickable object.
    /// Only the request dimensions travel with it. Purser recomputes every figure.
    fn agent_anchor(&self, route: &Route, data: Option<&Value>, columns: &str) -> Anchor {
        use crate::agent::api::ApiAnchor;
        let title = format!("{} · {}", route.title(), self.tab.label());
        let label = Some(title.clone());
        let mut fields = serde_json::Map::new();
        if let Some(id) = account(route) {
            fields.insert("account_id".into(), json!(id));
        } else if !self.group.is_empty() {
            fields.insert("group".into(), json!(self.group));
        }
        let benchmark = |count| {
            let values = self
                .benchmark
                .split(',')
                .map(str::trim)
                .filter(|v| !v.is_empty() && *v != "none")
                .take(count)
                .collect::<Vec<_>>();
            json!(values)
        };
        let chart_dates = data.and_then(|d| {
            let period = &d["period"];
            Some((period["start"].as_str()?, period["end"].as_str()?))
        });
        let api = match (self.tab, chart_dates) {
            (Tab::Holdings, _) if symbol(route).is_some() => {
                fields.insert("symbol".into(), json!(symbol(route)));
                fields.insert(
                    "columns".into(),
                    json!(match columns {
                        "Simple" => "simple",
                        "Performance" => "performance",
                        "Tax" => "tax",
                        _ => "custom",
                    }),
                );
                if !self.period.is_empty() {
                    fields.insert("period".into(), json!(self.period));
                }
                if !self.end.is_empty() {
                    fields.insert("as_of".into(), json!(self.end));
                }
                if !self.benchmark.is_empty() {
                    fields.insert("benchmark".into(), benchmark(1));
                }
                ApiAnchor::Holding { label, fields }
            }
            (Tab::Allocation, _) => {
                fields.insert("view".into(), json!("mix"));
                if !self.end.is_empty() {
                    fields.insert("as_of".into(), json!(self.end));
                }
                ApiAnchor::Allocation { label, fields }
            }
            (Tab::Tax | Tab::Sales | Tab::Unsold | Tab::Losses, _) => {
                if matches!(self.tab, Tab::Tax | Tab::Sales)
                    && let Ok(year) = self.year.parse::<u16>()
                    && (1900..=9999).contains(&year)
                {
                    fields.insert("year".into(), json!(year));
                }
                if self.tab == Tab::Sales {
                    fields.insert("part".into(), json!("sold_table"));
                } else if matches!(self.tab, Tab::Unsold | Tab::Losses) {
                    fields.insert("part".into(), json!("unsold_table"));
                    fields.insert(
                        "view".into(),
                        json!(if self.tab == Tab::Losses {
                            "losses"
                        } else if self.lots {
                            "lot"
                        } else {
                            "holding"
                        }),
                    );
                }
                ApiAnchor::TaxSummary { label, fields }
            }
            (Tab::History | Tab::Performance, Some((start, end))) => {
                fields.remove("account_id");
                if self.tab == Tab::Performance {
                    if let Some(sym) = symbol(route) {
                        fields.insert("symbol".into(), json!(sym));
                    }
                    if !self.benchmark.is_empty() {
                        fields.insert("benchmark".into(), benchmark(2));
                    }
                }
                ApiAnchor::Chart {
                    chart: if self.tab == Tab::History {
                        "asset_mix"
                    } else {
                        "investment_performance"
                    }
                    .into(),
                    range: json!({"start": start, "end": end}),
                    account_id: account(route).map(str::to_owned),
                    budget_id: None,
                    category: None,
                    series: None,
                    label,
                    fields,
                }
            }
            _ => {
                let mut page = Anchor::page_item(route, title);
                if let ApiAnchor::Page { filters, .. } = &mut page.api {
                    let fields = filters.get_or_insert_with(Default::default);
                    fields.insert("tab".into(), json!(self.tab.label().to_lowercase()));
                    let mut benchmarks = vec![];
                    for (key, value) in self.query(route).1 {
                        if key == "benchmark" {
                            benchmarks.push(value);
                        } else if !matches!(key.as_str(), "cursor" | "chart") {
                            fields.insert(key, json!(value));
                        }
                    }
                    if !benchmarks.is_empty() {
                        fields.insert("benchmark".into(), json!(benchmarks));
                    }
                }
                return page;
            }
        };
        Anchor { label: title, api }
    }
}
