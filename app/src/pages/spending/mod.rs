//! Spending report (the web's `pages/Spending.tsx`). Every drill-down carries the same dates and
//! posting filters.
//!
//! The period in words and the comparison it is against; the Income, Spending and Left over
//! tiles with the change from the period before as a sentence (the spending chart read's
//! tiles); the month by month chart; and "Where it went" ([`where_it_went`]) as the kit's table:
//! a share bar, whole-percent shares, the change as a sentence, categories that open under their
//! own row, one View transactions link per row.
//!
//! Keys (the registry's): j/k, the arrows, Home/End and Page Up/Down move in Where it went;
//! → opens the focused category in place, ← closes it (or goes to its parent); Enter opens its
//! transactions; `[` and `]` step the period (L75). Every one is also a click.
mod period;
pub(super) mod shared;
mod where_it_went;
use crate::{
    charts::{ChartEvent, ChartView, Opened, Request, model::Chart, read::Day},
    commands::{
        CollapseItem, CommandId, ExpandItem, NextPeriod, OpenItem, PERIOD, PrevPeriod, SelectFirst,
        SelectLast, SelectNext, SelectPageDown, SelectPageUp, SelectPrev,
    },
    kit::{
        controls,
        filters::{
            Account, AccountFilter, AccountsFilter, AccountsFilterEvent, DateRange, DateRangeEvent,
        },
        notice::Notice,
        page_header::PageHeader,
        table::{self, Column, Row, Table},
        values,
    },
    nav::Route,
    pages::{
        Page,
        bills::widgets::{Choice, Opt, note},
    },
    reads,
    shell::{
        self,
        agent_panel::{self, Anchor},
        state::AppState,
    },
    ui::{self, PressExt as _},
};
use chrono::NaiveDate as Date;
use gpui::{
    App, Context, Entity, FocusHandle, Focusable, Render, Window, div, prelude::*, px, rems,
};
use gpui_component::Selectable as _;
use period::{PRESETS, Period, Range};
use rust_decimal::Decimal;
use shared::*;
use std::collections::{BTreeSet, HashMap};
use where_it_went::{Line, LineKind};

fn query(range: (Date, Date), filters: &AccountFilter, extra: &[(&str, &str)]) -> String {
    let mut q = url::form_urlencoded::Serializer::new(String::new());
    q.append_pair("start", &range.0.to_string())
        .append_pair("end", &range.1.to_string());
    for (k, v) in filters.pairs() {
        q.append_pair(&k, &v);
    }
    for (k, v) in extra {
        q.append_pair(k, v);
    }
    q.finish()
}
fn day(date: Date) -> Day {
    Day::parse(&date.to_string()).expect("validated ledger date")
}
pub struct SpendingPage {
    state: Entity<AppState>,
    focus: FocusHandle,
    data: Data,
    period: Period,
    range: Option<Range>,
    today: Option<Date>,
    /// The Custom dates control, made once the ledger's day is known.
    dates: Option<Entity<DateRange>>,
    error: Option<String>,
    chart: Option<Entity<ChartView>>,
    filters: AccountFilter,
    accounts_filter: Entity<AccountsFilter>,
    payees: bool,
    month_category: String,
    month_picker: Choice,
    trend: Option<Range>,
    show_chart: bool,
    /// Where it went: its tab stop, the focused line (by id, so a new read keeps it), the
    /// categories open in place and their reads.
    table_focus: FocusHandle,
    focused: Option<String>,
    open: BTreeSet<String>,
    children: HashMap<String, Child>,
    next_child: u64,
    /// Where it went's width as last drawn: the change moves under the name when it is narrow
    /// (a narrow window, or the agent panel beside the page).
    where_width: std::rc::Rc<std::cell::Cell<gpui::Pixels>>,
}

/// A category's sub-categories, read while it is open.
struct Child {
    epoch: u64,
    _watch: Option<reads::Watch>,
    body: Option<serde_json::Value>,
}

impl Focusable for SpendingPage {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}
impl Page for SpendingPage {
    fn route(&self) -> Route {
        Route::Spending
    }
    fn draws_header(&self) -> bool {
        true
    }
    fn save_view(&self, _: &Window, _: &App) -> Option<crate::pages::ViewState> {
        Some(crate::pages::ViewState::new(SpendingView {
            period: self.period,
            trend: self.trend,
            filters: self.filters.clone(),
            payees: self.payees,
            month_category: self.month_category.clone(),
            open: self.open.clone(),
            focused: self.focused.clone(),
            show_chart: self.show_chart,
        }))
    }
    fn restore_view(
        &mut self,
        view: crate::pages::ViewState,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(v) = view.take::<SpendingView>() else {
            return;
        };
        self.period = v.period;
        self.trend = v.trend;
        self.filters = v.filters;
        self.payees = v.payees;
        self.month_category = v.month_category;
        self.open = v.open;
        self.focused = v.focused;
        self.show_chart = v.show_chart;
        self.load(cx);
    }
    fn commands(&self) -> &'static [CommandId] {
        &[CommandId::PrevPeriod, CommandId::NextPeriod]
    }
    fn hints(&self) -> &'static [CommandId] {
        &[
            CommandId::SelectNext,
            CommandId::ExpandItem,
            CommandId::OpenItem,
            CommandId::PrevPeriod,
        ]
    }
    fn run_command(&mut self, id: CommandId, _: &mut Window, cx: &mut Context<Self>) -> bool {
        match id {
            CommandId::PrevPeriod => self.step(false, cx),
            CommandId::NextPeriod => self.step(true, cx),
            _ => return false,
        }
        true
    }
    fn anchor(&self, w: &Window, cx: &App) -> Option<Anchor> {
        if self.table_focus.contains_focused(w, cx) {
            let lines = self.lines(cx);
            let line = self.focused_ix(&lines).map(|ix| &lines[ix])?;
            return Some(Anchor::page_item(
                &Route::Spending,
                format!("Spending: {}", line.spoken()),
            ));
        }
        self.chart.as_ref()?.read(cx).anchor(w, cx)
    }
}
impl Report for SpendingPage {
    fn reads(&mut self) -> &mut Data {
        &mut self.data
    }
    fn chart_for_update(&self, key: &str) -> Option<&Entity<ChartView>> {
        self.chart.as_ref().filter(|_| key == "groups")
    }
    fn changed(&mut self, key: &str, cx: &mut Context<Self>) {
        if key == "accounts" {
            let list = Account::list(self.data.get(key));
            self.accounts_filter
                .update(cx, |f, cx| f.set_accounts(list, cx));
        }
        if key == "clock" {
            let day = txt(self.data.get(key), "ledger_today").parse().ok();
            if day != self.today {
                self.today = day;
                self.load(cx);
            }
        }
    }
}
impl SpendingPage {
    pub fn new(state: Entity<AppState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut page = Self {
            state,
            focus: cx.focus_handle().tab_stop(true),
            data: Data::default(),
            period: Period::Month,
            range: None,
            today: None,
            dates: None,
            error: None,
            chart: None,
            filters: AccountFilter::default(),
            accounts_filter: cx.new(|cx| AccountsFilter::new("spending-accounts", cx)),
            payees: false,
            month_category: "expenses".into(),
            month_picker: Choice::new(
                Vec::new(),
                "",
                true,
                window,
                cx,
                |p: &mut Self, category, _, cx| {
                    p.month_category = category;
                    p.load(cx);
                },
            ),
            trend: None,
            show_chart: false,
            table_focus: cx.focus_handle().tab_stop(true),
            focused: None,
            open: BTreeSet::new(),
            children: HashMap::new(),
            next_child: 0,
            where_width: Default::default(),
        };
        cx.subscribe(
            &page.accounts_filter,
            |p, _, AccountsFilterEvent::Changed(f), cx| {
                p.filters = f.clone();
                p.load(cx);
            },
        )
        .detach();
        on_session_change(&page.state, cx, |p| {
            p.data.clear();
            p.filters = AccountFilter::default();
            p.month_category = "expenses".into();
            p.error = None;
            p.period = Period::Month;
            p.chart = None;
            p.range = None;
            p.trend = None;
            p.show_chart = false;
            p.today = None;
            p.focused = None;
            p.open.clear();
            p.children.clear();
        });
        cx.observe_global::<reads::Reads>(|p, cx| p.start_reads(cx))
            .detach();
        page.start_reads(cx);
        page
    }
    fn start_reads(&mut self, cx: &mut Context<Self>) {
        self.data.clear();
        self.today = None;
        self.range = None;
        self.chart = None;
        self.data.watch("clock", "/clock", cx);
        self.data.watch(
            "accounts",
            "/accounts?include_hidden=true&include_closed=true",
            cx,
        );
        self.data.watch(
            "any",
            "/spending/summary?group_by=category&rollup=true&limit=1",
            cx,
        );
        cx.notify();
    }
    fn load(&mut self, cx: &mut Context<Self>) {
        let Some(today) = self.today else { return };
        let Some(r) = self.period.range(today) else {
            self.error = Some("Choose dates with a valid preceding period.".into());
            cx.notify();
            return;
        };
        self.error = None;
        self.range = Some(r);
        let req = Request::Spending {
            start: day(r.start),
            end: day(r.end),
            limit: 200,
            previous: Some((day(r.previous_start), day(r.previous_end))),
            accounts: self.filters.pairs(),
        };
        if let Some(c) = &self.chart {
            c.update(cx, |chart, cx| chart.load(req, cx));
        } else {
            let chart = cx.new(|cx| ChartView::new(req, self.state.clone(), cx));
            // The report header uses the chart's existing server tiles, even while folded.
            cx.observe(&chart, |_, _, cx| cx.notify()).detach();
            cx.subscribe(&chart, |p, _, event, cx| {
                if let ChartEvent::Opened(Opened::Category(path)) = event {
                    p.payees = false;
                    p.focused = Some(path.clone());
                    p.set_open(path, true, cx);
                    p.groups(cx);
                    cx.notify();
                }
            })
            .detach();
            self.chart = Some(chart);
        }
        self.groups(cx);
        self.reload_children(cx);
        // Keep the comparison window stable while inspecting individual bars.
        let r = self.trend.unwrap_or(r);
        let dates = r.months();
        let span = (dates[0], r.end);
        let cats = query(
            span,
            &self.filters,
            &[
                ("group_by", "category"),
                ("rollup", "true"),
                ("limit", "200"),
            ],
        );
        self.data
            .watch("categories", &format!("/spending/summary?{cats}"), cx);
        let q = query(
            span,
            &self.filters,
            &[
                ("group_by", "month"),
                ("category", &self.month_category),
                ("limit", &dates.len().to_string()),
            ],
        );
        self.data
            .watch("months", &format!("/spending/summary?{q}"), cx);
        cx.notify();
    }
    fn groups(&mut self, cx: &mut Context<Self>) {
        let Some(r) = self.range else { return };
        let mut params = if self.payees {
            vec![("group_by", "payee")]
        } else {
            vec![("group_by", "category"), ("rollup", "true")]
        };
        params.push(("limit", if self.payees { "50" } else { "200" }));
        // A payee's change is the server's, from the period compared with. A server that does
        // not know these two ignores them (`where_it_went::payees`).
        let before = (r.previous_start.to_string(), r.previous_end.to_string());
        if self.payees {
            params.push(("previous_start", &before.0));
            params.push(("previous_end", &before.1));
        }
        let q = query((r.start, r.end), &self.filters, &params);
        self.data
            .watch("groups", &format!("/spending/summary?{q}"), cx);
        cx.notify();
    }
    fn switch(&mut self, period: Period, cx: &mut Context<Self>) {
        self.trend = None;
        self.period = period;
        self.load(cx);
    }
    fn destination(&self, key: &str, what: &str, r: Range) -> Route {
        Route::Transactions {
            query: query((r.start, r.end), &self.filters, &[(what, key)]),
        }
    }

    // ---- Where it went ---------------------------------------------------------------------------

    /// The previous period's name in the change sentences ("November").
    fn previous_name(&self, r: Range) -> String {
        let today = self.today.map(|d| d.to_string()).unwrap_or_default();
        values::previous_name(
            &r.previous_start.to_string(),
            &r.previous_end.to_string(),
            &today,
        )
    }

    /// The table's lines as the reads stand; empty while they load.
    fn lines(&self, cx: &App) -> Vec<Line> {
        let Some(r) = self.range else {
            return Vec::new();
        };
        let previous = self.previous_name(r);
        if self.payees {
            let data = self.data.get("groups");
            if data.is_null() {
                return Vec::new();
            }
            return where_it_went::payees(data, &previous);
        }
        let Some(Chart::Spending(s)) = self.chart.as_ref().and_then(|c| c.read(cx).chart()) else {
            return Vec::new();
        };
        let children = self
            .children
            .iter()
            .filter_map(|(k, c)| c.body.clone().map(|b| (k.clone(), b)))
            .collect();
        where_it_went::categories(&s.bars, s.total.as_str(), &previous, &self.open, &children)
    }

    /// The focused line's index: the one the person moved to, else the first row.
    fn focused_ix(&self, lines: &[Line]) -> Option<usize> {
        self.focused
            .as_ref()
            .and_then(|id| lines.iter().position(|l| &l.id == id))
            .or_else(|| lines.iter().position(|l| l.kind != LineKind::Note))
    }

    fn move_focus(&mut self, by: isize, to: Option<usize>, cx: &mut Context<Self>) {
        let lines = self.lines(cx);
        let rows: Vec<usize> = (0..lines.len())
            .filter(|&i| lines[i].kind != LineKind::Note)
            .collect();
        if rows.is_empty() {
            return;
        }
        let here = self
            .focused_ix(&lines)
            .and_then(|ix| rows.iter().position(|&r| r == ix))
            .unwrap_or(0);
        let next = match to {
            Some(0) => 0,
            Some(_) => rows.len() - 1,
            None => table::moved(here, by, rows.len()),
        };
        self.focused = Some(lines[rows[next]].id.clone());
        cx.notify();
    }

    /// Open or close a category in place; an open one reads its sub-categories.
    fn set_open(&mut self, key: &str, open: bool, cx: &mut Context<Self>) {
        if open {
            if self.open.insert(key.to_string()) {
                self.watch_child(key.to_string(), cx);
            }
        } else {
            self.open.remove(key);
            self.children.remove(key);
            // Closing a parent closes what was open under it.
            let under = format!("{key}.");
            self.open.retain(|k| !k.starts_with(&under));
            self.children.retain(|k, _| !k.starts_with(&under));
        }
        cx.notify();
    }

    fn reload_children(&mut self, cx: &mut Context<Self>) {
        self.children.clear();
        for key in self.open.clone() {
            self.watch_child(key, cx);
        }
    }

    /// `GET /spending/summary?group_by=category&rollup=true&category=…` over the period.
    fn watch_child(&mut self, key: String, cx: &mut Context<Self>) {
        let Some(r) = self.range else { return };
        self.next_child += 1;
        let epoch = self.next_child;
        let q = query(
            (r.start, r.end),
            &self.filters,
            &[
                ("group_by", "category"),
                ("rollup", "true"),
                ("category", &key),
                ("limit", "200"),
            ],
        );
        let weak = cx.entity().downgrade();
        let k = key.clone();
        let cb: reads::OnBody = std::rc::Rc::new(move |body, cx| {
            weak.update(cx, |page, cx| {
                if let Some(child) = page.children.get_mut(&k)
                    && child.epoch == epoch
                {
                    child.body = Some(body.unwrap_or_else(|_| serde_json::json!({"groups": []})));
                    cx.notify();
                }
            })
            .ok();
        });
        let watch = reads::watch(&format!("/spending/summary?{q}"), cb, cx);
        self.children.insert(
            key,
            Child {
                epoch,
                _watch: watch,
                body: None,
            },
        );
    }

    /// → : open the focused category, or step into it when it is open.
    fn expand(&mut self, cx: &mut Context<Self>) {
        let lines = self.lines(cx);
        let Some(ix) = self.focused_ix(&lines) else {
            return;
        };
        let line = &lines[ix];
        if !line.children {
            return;
        }
        if line.open {
            if let Some(child) = lines.get(ix + 1).filter(|l| l.kind == LineKind::Row) {
                self.focused = Some(child.id.clone());
                cx.notify();
            }
        } else {
            let key = line.key.clone();
            self.focused = Some(line.id.clone());
            self.set_open(&key, true, cx);
        }
    }

    /// ← : close the focused category, or go to its parent.
    fn collapse(&mut self, cx: &mut Context<Self>) {
        let lines = self.lines(cx);
        let Some(ix) = self.focused_ix(&lines) else {
            return;
        };
        if lines[ix].open {
            let key = lines[ix].key.clone();
            self.set_open(&key, false, cx);
        } else if let Some(parent) = where_it_went::parent_of(&lines, ix) {
            self.focused = Some(lines[parent].id.clone());
            cx.notify();
        }
    }

    /// Enter, or the row's link: the transactions the row counts.
    fn open_line(&mut self, line: &Line, w: &mut Window, cx: &mut Context<Self>) {
        let (Some(r), Some((what, key))) = (self.range, line.link.clone()) else {
            return;
        };
        let route = self.destination(&key, what, r);
        if let Some(kind) = agent_panel::take_pick(cx) {
            agent_panel::ask(kind, vec![Anchor::page(&route)], w, cx);
        } else {
            shell::navigate(route, w, cx);
        }
    }

    fn open_focused(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let lines = self.lines(cx);
        if let Some(ix) = self.focused_ix(&lines) {
            let line = lines[ix].clone();
            self.open_line(&line, w, cx);
        }
    }

    fn details(&self, w: &mut Window, cx: &mut Context<Self>) -> gpui::Div {
        let width = self.where_width.get();
        // The link column is as wide as its words in the UI font (Omarchy's monospace is wider);
        // the change moves under the name when the full row would not fit.
        let link_width = table::text_width("View transactions", rems(0.875), rems(8.5), w, cx);
        let narrow_below = 47.5 + link_width.0;
        let compact = if width > px(0.) {
            width / w.rem_size() < narrow_below
        } else {
            w.viewport_size().width / w.rem_size() < 84.
        };
        let views = [(false, "Categories"), (true, "Payees")];
        let body = ui::surface(cx).child(
            row()
                .justify_between()
                .child(
                    ui::heading("where", 2, "Where it went")
                        .font_weight(gpui::FontWeight::SEMIBOLD),
                )
                .child(controls::segmented(
                    "where-view",
                    &views,
                    self.payees,
                    controls::chosen(cx, |p: &mut Self, payees, _, cx| {
                        if p.payees != payees {
                            p.payees = payees;
                            p.focused = None;
                            p.groups(cx);
                        }
                    }),
                )),
        );
        let lines = self.lines(cx);
        if lines.is_empty() {
            // A read that failed says so itself: the notice above, or the chart.
            let failed = if self.payees {
                self.data.error("groups").is_some()
            } else {
                self.chart
                    .as_ref()
                    .is_some_and(|c| c.read(cx).error().is_some())
            };
            return body.when(!failed, |b| {
                b.child(note("Loading categories and payees…", cx))
            });
        }
        let focused = self.focused_ix(&lines);
        let name = if self.payees { "Payee" } else { "Category" };
        // Narrow, the name (with the change under it) takes the room the bar and change leave.
        let mut columns = vec![if compact {
            Column::fill("name", name)
        } else {
            Column::words("name", name, rems(18.))
        }];
        if !compact {
            columns.push(Column::fill("bar", ""));
        }
        columns.push(Column::number("share", "Share", rems(3.5)));
        if !compact {
            columns.push(Column::words("change", "Change", rems(16.)));
        }
        columns.push(Column::amount("amount", "Amount"));
        let t = crate::appearance::tokens(cx);
        let muted = crate::appearance::hsla(t.text_secondary);
        let mut rows = Vec::new();
        for (ix, line) in lines.iter().enumerate() {
            let mut row = match line.kind {
                LineKind::Row => Row::item(format!("line-{ix}"), line.spoken()),
                LineKind::Total => Row::total(format!("line-{ix}"), line.spoken()),
                LineKind::Note => Row::item(format!("line-{ix}"), line.name.clone()),
            }
            .depth(line.depth)
            .open(line.children.then_some(line.open));
            if line.kind == LineKind::Note {
                row = row.cell(div().text_sm().text_color(muted).child(line.name.clone()));
                rows.push(row);
                continue;
            }
            let name = div()
                .flex()
                .flex_col()
                .min_w_0()
                .child(
                    div()
                        .truncate()
                        .when(line.depth == 0, |d| {
                            d.font_weight(gpui::FontWeight::SEMIBOLD)
                        })
                        .when(line.depth > 0, |d| d.text_color(muted))
                        .child(line.name.clone()),
                )
                .when_some(line.change.clone().filter(|_| compact), |d, c| {
                    d.child(div().text_xs().text_color(muted).truncate().child(c))
                });
            row = row.cell(name);
            if !compact {
                row = row.cell(match &line.share {
                    Some(s) if line.kind == LineKind::Row => {
                        table::share_bar(s.width, cx).into_any_element()
                    }
                    _ => div().into_any_element(),
                });
            }
            row = row.cell(
                div().text_sm().child(
                    line.share
                        .as_ref()
                        .map(|s| s.label.clone())
                        .unwrap_or_default(),
                ),
            );
            if !compact {
                row = row.cell(
                    div()
                        .text_sm()
                        .text_color(muted)
                        .truncate()
                        .child(line.change.clone().unwrap_or_default()),
                );
            }
            row = row.cell(
                div()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(values::money(line.total.as_deref(), "USD")),
            );
            if line.link.is_some() {
                let what = if line.kind == LineKind::Total {
                    "all spending".to_string()
                } else {
                    line.name.clone()
                };
                let target = line.clone();
                row = row.end(
                    controls::link(format!("tx-{ix}"), "View transactions")
                        .accessibility_label(format!("View transactions for {what}"))
                        .on_press(ui::pressed(cx, move |p, w, cx| p.open_line(&target, w, cx))),
                );
            }
            let id = line.id.clone();
            let key = line.key.clone();
            let toggles = line.children;
            let open = line.open;
            row = row.on_press(std::rc::Rc::new(ui::pressed(cx, move |p, w, cx| {
                w.focus(&p.table_focus, cx);
                p.focused = Some(id.clone());
                if toggles {
                    p.set_open(&key, !open, cx);
                }
                cx.notify();
            })));
            if toggles {
                let key = line.key.clone();
                let id = line.id.clone();
                row = row.on_toggle(std::rc::Rc::new(ui::pressed(cx, move |p, _, cx| {
                    p.focused = Some(id.clone());
                    p.set_open(&key, !open, cx);
                })));
            }
            rows.push(row);
        }
        let focused_here = self.table_focus.contains_focused(w, cx);
        let table = Table::new(
            "where-table",
            if self.payees {
                "Spending by payee"
            } else {
                "Spending by category"
            },
            columns,
        )
        .rows(rows)
        // The focused row shows once the person is in the table or has moved to a row.
        .focused(focused.filter(|_| focused_here || self.focused.is_some()))
        .track_focus(&self.table_focus)
        .end_width(link_width)
        .render(w, cx)
        .rounded_md()
        .border_2()
        .border_color(ui::focus_border(focused_here, cx))
        .on_action(cx.listener(|p, _: &SelectNext, _, cx| p.move_focus(1, None, cx)))
        .on_action(cx.listener(|p, _: &SelectPrev, _, cx| p.move_focus(-1, None, cx)))
        .on_action(cx.listener(|p, _: &SelectPageDown, _, cx| p.move_focus(10, None, cx)))
        .on_action(cx.listener(|p, _: &SelectPageUp, _, cx| p.move_focus(-10, None, cx)))
        .on_action(cx.listener(|p, _: &SelectFirst, _, cx| p.move_focus(0, Some(0), cx)))
        .on_action(cx.listener(|p, _: &SelectLast, _, cx| p.move_focus(0, Some(1), cx)))
        .on_action(cx.listener(|p, _: &ExpandItem, _, cx| p.expand(cx)))
        .on_action(cx.listener(|p, _: &CollapseItem, _, cx| p.collapse(cx)))
        .on_action(cx.listener(|p, _: &OpenItem, w, cx| p.open_focused(w, cx)));
        // Measure the table as drawn; a width that crosses the line draws again.
        let cell = self.where_width.clone();
        let page = cx.entity().downgrade();
        let line = narrow_below;
        let measure = gpui::canvas(
            move |bounds, window, cx| {
                let rem = window.rem_size();
                let was = cell.replace(bounds.size.width);
                if (was / rem < line) != (bounds.size.width / rem < line) {
                    let page = page.clone();
                    cx.defer(move |cx| {
                        page.update(cx, |_, cx| cx.notify()).ok();
                    });
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full();
        body.child(
            div()
                .relative()
                .flex()
                .flex_col()
                .child(measure)
                .child(table),
        )
    }

    /// `[` and `]`: the period before or after, of the same length (L75).
    fn step(&mut self, forward: bool, cx: &mut Context<Self>) {
        let (Some(r), Some(today)) = (self.range, self.today) else {
            return;
        };
        if let Some(period) = r.step(forward, today) {
            self.switch(period, cx);
        }
    }
}
/// Spending as the person left it, for Back (`Page::save_view`).
struct SpendingView {
    period: Period,
    trend: Option<Range>,
    filters: AccountFilter,
    payees: bool,
    month_category: String,
    open: BTreeSet<String>,
    focused: Option<String>,
    show_chart: bool,
}

impl SpendingPage {
    /// The page header: the title, and the period with the one it is compared with.
    fn header(&self) -> PageHeader {
        let mut h = PageHeader::new("Spending");
        if let Some(r) = self.range {
            h = h.fact(format!(
                "{}, compared with {}",
                values::period(&r.start.to_string(), &r.end.to_string()),
                values::period_in(
                    &r.previous_start.to_string(),
                    &r.previous_end.to_string(),
                    Some(chrono::Datelike::year(&r.end))
                )
            ));
        }
        h
    }

    /// The Custom dates control (`kit::filters::DateRange`), made once the ledger's day is
    /// known; it shows the period when it is not one of the presets (a month's bar included).
    fn dates_control(
        &mut self,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<DateRange>> {
        let today = self.today?;
        if self.dates.is_none() {
            let d = cx.new(|cx| {
                DateRange::new(
                    "spending-dates",
                    "Custom dates",
                    Vec::new(),
                    &today.to_string(),
                    w,
                    cx,
                )
                .both_ends()
            });
            cx.subscribe(&d, |p, _, DateRangeEvent::Changed(range), cx| match range {
                Some((Some(a), Some(b))) => match Period::custom(a, b) {
                    Some(period) => p.switch(period, cx),
                    None => {
                        p.error = Some("Enter valid dates, with From no later than To.".into());
                        cx.notify();
                    }
                },
                _ => p.switch(Period::Month, cx),
            })
            .detach();
            self.dates = Some(d);
        }
        let d = self.dates.clone()?;
        let want = match self.period {
            Period::Custom(a, b) => Some((Some(a.to_string()), Some(b.to_string()))),
            _ => None,
        };
        let shown = self
            .range
            .map(|r| (Some(r.start.to_string()), Some(r.end.to_string())));
        d.update(cx, |d, _| d.suggest(shown));
        if d.read(cx).value() != want.as_ref() {
            d.update(cx, |d, cx| d.set_value(want, w, cx));
        }
        Some(d)
    }
}

impl Render for SpendingPage {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut body = div()
            .id("spending")
            .key_context(PERIOD)
            .on_action(cx.listener(|p, _: &PrevPeriod, _, cx| p.step(false, cx)))
            .on_action(cx.listener(|p, _: &NextPeriod, _, cx| p.step(true, cx)))
            .track_focus(&self.focus)
            .size_full()
            .overflow_y_scroll()
            .p_4()
            .flex()
            .flex_col()
            .gap_3()
            .child(self.header());
        let preset = PRESETS
            .iter()
            .any(|(p, _)| *p == self.period)
            .then_some(self.period);
        let mut bar = row().child(controls::segmented(
            "period",
            &PRESETS.map(|(p, label)| (Some(p), label)),
            preset,
            controls::chosen(cx, |p: &mut Self, period: Option<Period>, _, cx| {
                if let Some(period) = period {
                    p.switch(period, cx)
                }
            }),
        ));
        if let Some(dates) = self.dates_control(w, cx) {
            bar = bar.child(dates);
        }
        if self.accounts_filter.read(cx).filter() != &self.filters {
            let f = self.filters.clone();
            self.accounts_filter.update(cx, |a, cx| a.set_filter(f, cx));
        }
        body = body.child(bar.child(self.accounts_filter.clone()));
        if let Some(e) = &self.error {
            body = body.child(Notice::error("spending-dates-error", e.clone()));
        }
        let problems = self
            .data
            .problems("spending-error", "Could not load spending.");
        // The notice says it for the parts below, too.
        let told = !problems.is_empty();
        body = body.children(problems);
        if self.data.get("any")["group_count"] == 0 {
            let actions = row()
                .child(button(
                    "categorize-transactions",
                    "Transactions",
                    cx,
                    |_, w, cx| {
                        shell::navigate(
                            Route::Transactions {
                                query: String::new(),
                            },
                            w,
                            cx,
                        )
                    },
                ))
                .child(button("categorization-rules", "Rules", cx, |_, w, cx| {
                    shell::navigate(
                        Route::Settings {
                            section: "rules".into(),
                        },
                        w,
                        cx,
                    )
                }));
            return body.child("No categorized spending yet. Categorize transactions to see where the money went.").child(actions);
        }
        let (Some(r), Some(chart)) = (self.range, &self.chart) else {
            return body.when(!told, |b| {
                b.child(
                    div()
                        .debug_selector(|| "spending-waiting".into())
                        .child("Waiting for the ledger date…"),
                )
            });
        };
        body = body.child(row().justify_end().child(button(
            "category-chart",
            if self.show_chart {
                "Hide category chart"
            } else {
                "Show category chart"
            },
            cx,
            |p, _, cx| {
                p.show_chart = !p.show_chart;
                cx.notify();
            },
        )));
        let report = chart.read(cx);
        if told && report.chart().is_none() && report.error().is_some() {
            // Nothing to draw.
        } else if self.show_chart || report.error().is_some() {
            body = body.child(chart.clone());
        } else if !report.is_loading()
            && let Some(Chart::Spending(s)) = report.chart()
        {
            let before = self.previous_name(r);
            let t = &s.tiles;
            let prev = t.previous.as_ref();
            let change = |c: Option<&crate::charts::read::Money>| {
                c.map(|c| values::change(c.as_str(), &before))
                    .unwrap_or_default()
            };
            let left_hint = [
                t.left_over_pct.map(|p| format!("{p}% of income")),
                prev.map(|p| values::change(p.left_over_change.as_str(), &before)),
            ]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" · ");
            let tokens = crate::appearance::tokens(cx);
            let left_colour = match values::sign(t.left_over.as_str()) {
                1 => Some(tokens.positive),
                -1 => Some(tokens.negative),
                _ => None,
            };
            body = body.child(
                row().flex_shrink_0().children([
                    ui::metric(
                        "Income",
                        values::money(Some(t.income.as_str()), "USD"),
                        change(prev.map(|p| &p.income_change)),
                        cx,
                    ),
                    ui::metric(
                        "Spending",
                        values::money(Some(t.spending.as_str()), "USD"),
                        change(prev.map(|p| &p.spending_change)),
                        cx,
                    ),
                    ui::metric(
                        "Left over",
                        values::money_signed(t.left_over.as_str(), "USD"),
                        left_hint,
                        cx,
                    )
                    .when_some(left_colour, |d, c| d.text_color(crate::appearance::hsla(c))),
                ]),
            );
        } else if chart.read(cx).error().is_none() {
            body = body.child(note("Loading income and spending…", cx));
        }
        let adj = &self.data.get("groups")["balance_adjustments"];
        if let Some(n) = adj["transaction_count"].as_i64().filter(|n| *n > 0) {
            body = body.child(note(
                format!(
                    "Balance adjustments, not counted as spending: {} ({})",
                    values::money(adj["total"].as_str(), "USD"),
                    values::plural(n, "transaction", "transactions")
                ),
                cx,
            ));
        }
        let mut categories = vec![Opt::new("expenses", "All spending")];
        let mut found = self.month_category == "expenses";
        for g in list(&self.data.get("categories")["groups"]) {
            let path = txt(g, "key");
            if path != "expenses" {
                found |= path == self.month_category;
                categories.push(Opt::new(path, txt(g, "name").to_owned()));
            }
        }
        if !found {
            categories.push(Opt::new(&self.month_category, self.month_category.clone()));
        }
        self.month_picker
            .sync(categories, &self.month_category, w, cx);
        let trend = self.trend.unwrap_or(r);
        let mut monthly = ui::surface(cx).child(
            row()
                .justify_between()
                .child(
                    ui::heading("month-chart", 2, "Month by month")
                        .font_weight(gpui::FontWeight::SEMIBOLD),
                )
                .child(note(
                    format!(
                        "{} – {}",
                        trend.months()[0].format("%b %Y"),
                        trend.end.format("%b %Y")
                    ),
                    cx,
                ))
                .child(div().w(px(210.)).child(self.month_picker.element(
                    "month-category",
                    "Monthly spending category",
                    false,
                ))),
        );
        if let Some(today) = self.today
            && !self.data.get("months").is_null()
        {
            let months = list(&self.data.get("months")["groups"]);
            let mut grid = div()
                .id("monthly-bars")
                .flex()
                .items_end()
                .overflow_x_scroll()
                .w_full();
            let scale = crate::charts::draw::MonthBars::new(
                months
                    .iter()
                    .filter_map(|g| txt(g, "total").parse::<Decimal>().ok()),
                cx,
            );
            let compact = w.viewport_size().width / w.rem_size() < 84.;
            let mut selected = None;
            for (i, d) in trend.months().into_iter().enumerate() {
                let month = d.format("%Y-%m").to_string();
                let amount = months
                    .iter()
                    .find(|g| txt(g, "key") == month)
                    .map_or("0", |g| txt(g, "total"));
                let active = d >= period::month_start(r.start) && d <= r.end;
                let value = money(&amount.into());
                let label = format!("{} · {value}", d.format("%B %Y"));
                let tooltip = label.clone();
                if active && period::month_start(r.start) == period::month_start(r.end) {
                    selected = Some(label.clone());
                }
                let mark = scale.bar(amount.parse().unwrap_or_default(), active);
                let select = move |p: &mut Self, cx: &mut Context<Self>| {
                    p.trend = Some(trend);
                    p.period = Period::month(d, today);
                    p.load(cx);
                };
                grid = grid.child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w(if compact { px(44.) } else { px(80.) })
                        .items_center()
                        .when(!compact, |column| {
                            column.child(note(value, cx).text_xs().max_w_full().truncate())
                        })
                        .child(
                            mark.id(format!("bar-{month}"))
                                .tooltip(move |w, cx| {
                                    gpui_component::tooltip::Tooltip::new(tooltip.clone())
                                        .build(w, cx)
                                })
                                .cursor_pointer()
                                .on_click(cx.listener(move |p, _, _, cx| select(p, cx))),
                        )
                        .child(
                            // A chart label: quiet, its chosen month filled; the year on the
                            // first bar and each January (P6).
                            ui::quiet_button(
                                format!("month-{month}"),
                                crate::charts::words::month_label(
                                    chrono::Datelike::year(&d),
                                    chrono::Datelike::month(&d),
                                    i == 0,
                                ),
                            )
                            .on_press(ui::pressed(cx, move |p, _, cx| select(p, cx)))
                            .tooltip(label.clone())
                            .accessibility_label(label)
                            .selected(active)
                            .toggled(active),
                        ),
                );
            }
            monthly = monthly.child(grid).when(compact, |d| {
                d.when_some(selected, |d, label| d.child(ui::section_label(label, cx)))
            });
        } else if self.data.error("months").is_none() {
            monthly = monthly.child(note("Loading monthly spending…", cx));
        }
        body = body.child(monthly);
        body.child(self.details(w, cx))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn drill_down_preserves_multiple_accounts_and_literal_payees() {
        let filters = AccountFilter::from_pairs([
            ("include_accounts", "a"),
            ("include_accounts", "b"),
            ("exclude_account_types", "loan"),
        ]);
        let q = query(
            ("2024-02-01".parse().unwrap(), "2024-02-29".parse().unwrap()),
            &filters,
            &[("payee", "A & B")],
        );
        assert!(q.contains("include_accounts=a&include_accounts=b"));
        assert!(q.contains("payee=A+%26+B"));
        assert!(q.contains("exclude_account_types=loan"));
    }

    /// Issue #173: one message, not the notice and "Waiting for the ledger date…" under it.
    #[gpui::test]
    fn an_unreachable_server_is_said_alone(cx: &mut gpui::TestAppContext) {
        let state = cx.update(|cx| {
            gpui_component::init(cx);
            crate::appearance::init(false, false, cx);
            crate::live::init(cx);
            cx.new(|_| AppState::new(crate::config::Config::default()))
        });
        let (page, vcx) = cx.add_window_view(move |w, cx| SpendingPage::new(state, w, cx));
        vcx.run_until_parked();
        assert!(vcx.debug_bounds("spending-waiting").is_some());
        page.update(vcx, |p, cx| {
            for key in ["clock", "categories"] {
                let lost = crate::net::NetError::Unreachable("gone".into());
                p.data.answer(key, Err(lost));
            }
            cx.notify();
        });
        vcx.run_until_parked();
        assert!(vcx.debug_bounds("spending-error-0").is_some());
        assert!(vcx.debug_bounds("spending-error-1").is_none());
        assert!(vcx.debug_bounds("spending-waiting").is_none());
    }
}
