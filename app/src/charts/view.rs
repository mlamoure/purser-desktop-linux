//! [`ChartView`]: one chart on a page. It asks for its read, draws it with [`super::draw`],
//! and gives every chart the same behaviour (DESIGN.md §9):
//!
//! - **Keyboard:** the plot is a focusable list of days (or bars): ←/→, j/k and ↑/↓ step,
//!   Home/End go to the ends, Page Up/Down move a week, Enter opens the day (the page decides:
//!   the Balance chart's page filters its register to that day). The focused day shows the
//!   same hover card the pointer shows.
//! - **Pointer:** hovering shows the card; a click opens the day under the pointer.
//! - **Scheduled days** (#36, purser decision 379), on a chart that marks them (the Balance
//!   chart with its forecast): the pointer snaps to a scheduled day within 12 px, `[` and `]`
//!   jump between them, and a click or Enter on a day with a card (scheduled transactions, or
//!   the lowest point) pins that card until Esc or a click anywhere else; a click on another
//!   day with a card moves the pin, a click on a day without one opens it and lets go.
//! - **Screen readers:** the plot's name is the chart's one-line summary; the focused day is
//!   its active item, read as its card ("Dec 18, 2026, forecast, Balance $1,819.16").
//! - **Agent:** the focused day is the anchor for Ask and Have it change (L5).
//! - **Ranges:** the Balance and Net worth charts offer the history windows the read says the
//!   history covers, and the Balance chart the forecast lengths; each switch asks again and
//!   keeps the chart on screen, dimmed, until the answer comes.

use super::draw::{BarPlot, LinePlot, Palette, Shared};
use super::model::{Chart, Opened, Tone};
use super::read::{Day, FORECAST_RANGES, HISTORY_RANGES};
use super::source::{self, Request};
use super::words;
use crate::agent::api::ApiAnchor;
use crate::appearance::{hsla, tokens};
use crate::commands::{
    Dismiss, NextDay, NextScheduled, OpenItem, PrevDay, PrevScheduled, SelectFirst, SelectLast,
    SelectNext, SelectPageDown, SelectPageUp, SelectPrev,
};
use crate::kit::controls;
use crate::kit::notice::read_failure;
use crate::live;
use crate::net::NetError;
use crate::report;
use crate::shell::agent_panel::{self, Anchor};
use crate::shell::state::AppState;
use crate::ui;
use gpui::{
    AccessibleAction, App, ClickEvent, Context, Entity, EventEmitter, FocusHandle, Focusable,
    IntoElement, Render, Role, SharedString, Window, div, prelude::*, px,
};
use std::rc::Rc;

/// The key context a chart's plot sets: a list that also steps with ← and →.
pub const KEY_CONTEXT: &str = "List Chart";

/// What a chart tells its page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChartEvent {
    /// Enter, or a click, on a day or bar.
    Opened(Opened),
    /// The person chose a forecast length (`None`: Off).
    Forecast(Option<u32>),
    /// A read arrived; `today` is the server's ledger day when the read carries it.
    Loaded { today: Option<Day> },
}

pub struct ChartView {
    request: Request,
    state: Entity<AppState>,
    chart: Option<Rc<Chart>>,
    loading: bool,
    error: Option<String>,
    /// [`live::opened`] as the read started, and the next try of one that could not reach the
    /// server.
    began: u64,
    retry: Option<gpui::Task<()>>,
    /// "Could not load the forecast: …" when the history was read alone.
    forecast_error: Option<String>,
    focus: FocusHandle,
    /// The focused item (a point or a bar), always one of the chart's steps.
    item: Option<usize>,
    /// The focused item's card is kept open (#36): until Esc or a click elsewhere.
    pinned: bool,
    shared: Shared,
    /// Each request's number; an answer to an older one is dropped.
    generation: u64,
    started: bool,
    /// The page's own title for the chart ("Spending in December"), instead of the chart's.
    title: Option<SharedString>,
    /// A line the page adds under the tiles (the Overview's budget line), and whether it warns.
    line: Option<(SharedString, bool)>,
    /// The page's own part at the card's foot (the Overview's Including unvested lines).
    footer: Option<gpui::AnyView>,
    /// The Balance legend's keys and the Could dip line: tab stops that show their hint while
    /// focused (purser#1490, L57).
    legend_focus: std::collections::HashMap<&'static str, FocusHandle>,
    /// The page's sentence for a chart with nothing to draw, instead of the chart's own (the
    /// Overview's "No spending yet this month.").
    empty: Option<SharedString>,
    /// A dated chart's plot height chosen by its page (the account page's shorter chart),
    /// instead of a share of the window.
    plot_height: Option<f32>,
    /// The compact chart's figures in a column beside its plot, not a line above it (the
    /// account page in a window wide enough, so the chart takes less height).
    tiles_beside: bool,
    /// No forecast lengths to choose (a closed account).
    no_forecast: bool,
}

impl EventEmitter<ChartEvent> for ChartView {}

/// Below this window height (logical pixels) a chart draws its compact card.
const SHORT_WINDOW: f32 = 820.;

/// The compact chart's plot height (logical pixels), without the row of scheduled days: room
/// for the value axis' three labels, the date axis and a day's card.
pub const COMPACT_PLOT: f32 = 170.;

/// A week of days, for Page Up and Page Down.
const PAGE: usize = 7;

impl ChartView {
    /// A press handler for `ui::on_press`: `f` runs on this chart (#28).
    fn pressed(
        cx: &Context<Self>,
        f: impl Fn(&mut Self, &mut Context<Self>) + 'static,
    ) -> impl Fn(&mut Window, &mut App) + 'static {
        let this = cx.entity().downgrade();
        move |_, cx| {
            this.update(cx, |this, cx| f(this, cx)).ok();
        }
    }

    pub fn new(request: Request, state: Entity<AppState>, cx: &mut Context<Self>) -> Self {
        cx.observe(&state, |this, _, cx| this.start(cx)).detach();
        let mut this = ChartView {
            request,
            state,
            chart: None,
            loading: false,
            error: None,
            began: 0,
            retry: None,
            forecast_error: None,
            focus: cx.focus_handle().tab_stop(true),
            item: None,
            pinned: false,
            shared: Shared::default(),
            generation: 0,
            started: false,
            no_forecast: false,
            title: None,
            line: None,
            footer: None,
            empty: None,
            plot_height: None,
            tiles_beside: false,
            legend_focus: ["balance", "put-in", "forecast", "band", "dip"]
                .into_iter()
                .map(|k| (k, cx.focus_handle().tab_stop(true)))
                .collect(),
        };
        this.start(cx);
        this
    }

    /// Load once a source exists (signed in, or synthetic).
    fn start(&mut self, cx: &mut Context<Self>) {
        if self.started {
            return;
        }
        let s = self.state.read(cx);
        if s.config.synthetic || s.api.is_some() {
            self.started = true;
            let request = self.request.clone();
            self.load(request, cx);
        }
    }

    /// Title the chart as the page names it (`None`: the chart's own title).
    pub fn set_title(&mut self, title: Option<SharedString>, cx: &mut Context<Self>) {
        if self.title != title {
            self.title = title;
            cx.notify();
        }
    }

    /// A line of the page's under the tiles (`None`: none); `warn` draws it in the negative
    /// colour.
    pub fn set_line(&mut self, line: Option<(SharedString, bool)>, cx: &mut Context<Self>) {
        if self.line != line {
            self.line = line;
            cx.notify();
        }
    }

    /// A view of the page's drawn at the foot of the card, inside it.
    pub fn set_footer(&mut self, footer: Option<gpui::AnyView>, cx: &mut Context<Self>) {
        self.footer = footer;
        cx.notify();
    }

    /// The page's own sentence for an empty chart (`None`: the chart's, from the web).
    pub fn set_empty(&mut self, words: Option<SharedString>, cx: &mut Context<Self>) {
        if self.empty != words {
            self.empty = words;
            cx.notify();
        }
    }

    /// The sentence the chart shows in place of its plot, when it has nothing to draw.
    pub fn empty_words(&self) -> Option<SharedString> {
        let chart = self.chart.as_ref()?;
        chart.empty()?;
        Some(
            self.empty
                .clone()
                .unwrap_or_else(|| chart.empty().unwrap_or_default().into()),
        )
    }

    /// A shorter chart for a page that shows it with a list under it (the account page): the
    /// dated plot is [`COMPACT_PLOT`] high (plus the row of scheduled days) and the tiles sit on
    /// one line each, whatever the window's height. `false`: a share of the window, as before.
    pub fn set_compact(&mut self, compact: bool, cx: &mut Context<Self>) {
        let h = compact.then_some(COMPACT_PLOT);
        if self.plot_height != h {
            self.plot_height = h;
            cx.notify();
        }
    }

    /// The compact chart's figures in a column beside the plot (`true`), or on a line above it.
    /// The page decides from its width; only a chart [`set_compact`](Self::set_compact) uses it.
    pub fn tiles_beside(&self) -> bool {
        self.tiles_beside
    }

    /// Set [`tiles_beside`](Self::tiles_beside).
    /// The chart offers no forecast (a closed account's, as the web's).
    pub fn set_no_forecast(&mut self, no_forecast: bool, cx: &mut Context<Self>) {
        if self.no_forecast != no_forecast {
            self.no_forecast = no_forecast;
            cx.notify();
        }
    }

    pub fn set_tiles_beside(&mut self, beside: bool, cx: &mut Context<Self>) {
        if self.tiles_beside != beside {
            self.tiles_beside = beside;
            cx.notify();
        }
    }

    /// The page's line under the tiles, if any.
    pub fn line(&self) -> Option<&str> {
        self.line.as_ref().map(|(w, _)| w.as_ref())
    }

    /// The title shown.
    pub fn title(&self) -> Option<&str> {
        self.title.as_deref()
    }

    pub fn chart(&self) -> Option<&Chart> {
        self.chart.as_deref()
    }

    pub fn request(&self) -> &Request {
        &self.request
    }

    /// The focused item, if the chart has one.
    pub fn item(&self) -> Option<usize> {
        self.item
    }

    /// Whether the focused item's card is pinned (#36).
    pub fn is_pinned(&self) -> bool {
        self.pinned
    }

    /// Where `item` is drawn, in window coordinates (the plot's last frame).
    pub fn item_position(&self, item: usize) -> Option<gpui::Point<gpui::Pixels>> {
        let origin = self.shared.bounds.get()?.origin;
        let centre = *self.shared.layout.borrow().centres.get(item)?;
        Some(origin + centre)
    }

    pub fn is_loading(&self) -> bool {
        self.loading
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// Ask for `request` (a range switch asks for the same chart with another window).
    pub fn load(&mut self, request: Request, cx: &mut Context<Self>) {
        self.request = request.clone();
        self.began = live::opened(cx);
        self.retry = None;
        self.generation += 1;
        // Another window draws other days: a pinned card lets go.
        self.set_pinned(false, cx);
        let generation = self.generation;
        self.loading = true;
        self.error = None;
        cx.notify();
        let state = self.state.read(cx);
        if state.config.synthetic {
            // Answered on the next turn, as a server's would be, so a page that subscribes
            // right after building the chart still hears `Loaded`.
            let chart = request.synthetic();
            cx.spawn(async move |this, cx| {
                this.update(cx, |this, cx| {
                    if this.generation == generation {
                        this.loaded(chart, "synthetic", None, cx);
                    }
                })
                .ok();
            })
            .detach();
            return;
        }
        let Some(api) = state.api.clone() else {
            self.loading = false;
            return;
        };
        let rx = crate::net::spawn(async move {
            match source::fetch(&api, &request).await {
                Ok(chart) => Ok((chart, None)),
                // With the forecast on, a failed read draws the history alone, with the error
                // (as the web app's Balance card does).
                Err(e) if request.forecast().is_some() && !ends_the_sign_in(&e) => {
                    let history = request.with_forecast(None);
                    match source::fetch(&api, &history).await {
                        Ok(chart) => Ok((chart, Some(e.to_string()))),
                        Err(_) => Err(e),
                    }
                }
                Err(e) => Err(e),
            }
        });
        cx.spawn(async move |this, cx| {
            let result = rx
                .recv()
                .await
                .unwrap_or_else(|e| Err(NetError::Other(e.to_string())));
            this.update(cx, |this, cx| {
                if this.generation != generation {
                    return;
                }
                match result {
                    Ok((chart, forecast_error)) => this.loaded(chart, "server", forecast_error, cx),
                    Err(e) => this.failed(e, cx),
                }
            })
            .ok();
        })
        .detach();
    }

    /// A failed read keeps what is on screen, with the error.
    fn failed(&mut self, e: NetError, cx: &mut Context<Self>) {
        self.loading = false;
        let lost = matches!(e, NetError::Unreachable(_));
        if lost {
            self.retry = Some(live::once_back(cx, self.began, Self::read_again));
        }
        // An outage that is over by now is read past, not told.
        if lost && live::is_back(self.began, cx) {
            self.loading = true;
        } else {
            self.error = Some(read_failure(&e));
        }
        report::event(
            cx,
            "chart_failed",
            serde_json::json!({"chart": request_kind(&self.request), "error": e.to_string()}),
        );
        // A revoked grant or a changed server identity is the app's to handle.
        self.state.update(cx, |s, cx| s.request_failed(&e, cx));
        cx.notify();
    }

    /// The server may be back. The message stays until the chart is here.
    fn read_again(&mut self, cx: &mut Context<Self>) {
        let error = self.error.take();
        self.load(self.request.clone(), cx);
        self.error = error;
    }

    fn loaded(
        &mut self,
        chart: Chart,
        source: &str,
        forecast_error: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.loading = false;
        self.error = None;
        self.forecast_error = forecast_error;
        let steps = chart.steps();
        self.item = self
            .item
            .filter(|i| steps.contains(i))
            .or_else(|| chart.initial_item());
        report::event(
            cx,
            "chart_loaded",
            serde_json::json!({
                "chart": chart.kind(),
                "source": source,
                "path": self.request.path(),
                "summary": chart.summary(),
                "steps": steps.len(),
            }),
        );
        let today = chart.today().cloned();
        self.chart = Some(Rc::new(chart));
        cx.emit(ChartEvent::Loaded { today });
        cx.notify();
    }

    /// Move the focus by `delta` steps (clamped to the ends).
    fn step_by(&mut self, delta: isize, cx: &mut Context<Self>) {
        let Some(chart) = self.chart.clone() else {
            return;
        };
        let steps = chart.steps();
        if steps.is_empty() {
            return;
        }
        let at = self
            .item
            .and_then(|i| steps.iter().position(|s| *s == i))
            .unwrap_or(0);
        let to = at.saturating_add_signed(delta).min(steps.len() - 1);
        self.select(steps[to], cx);
    }

    /// `[` (back) and `]` (forward): the previous or next scheduled day (#36).
    fn scheduled_by(&mut self, forward: bool, cx: &mut Context<Self>) {
        let Some(chart) = self.chart.clone() else {
            return;
        };
        let days = chart.scheduled_days();
        if let Some(to) = super::model::scheduled_step(&days, self.item, forward) {
            self.select(to, cx);
        }
    }

    /// Where `item` and the plot are, in window coordinates (logical pixels), for the report:
    /// the desktop suite points at a day with them (#36).
    fn where_drawn(&self, item: Option<usize>) -> serde_json::Value {
        let at = item.and_then(|i| self.item_position(i));
        let plot = self.shared.bounds.get();
        serde_json::json!({
            "at": at.map(|p| [p.x.as_f32(), p.y.as_f32()]),
            "plot": plot.map(|b| [
                b.origin.x.as_f32(),
                b.origin.y.as_f32(),
                b.size.width.as_f32(),
                b.size.height.as_f32(),
            ]),
        })
    }

    /// Pin or let go of the focused item's card (#36), telling the report.
    fn set_pinned(&mut self, pinned: bool, cx: &mut Context<Self>) {
        if self.pinned == pinned {
            return;
        }
        self.pinned = pinned;
        if let Some(chart) = &self.chart {
            report::event(
                cx,
                "chart_pinned",
                serde_json::json!({
                    "chart": chart.kind(),
                    "item": self.item,
                    "pinned": pinned,
                    "label": self.item.and_then(|i| chart.card(i)).map(|c| c.spoken()),
                    "drawn": self.where_drawn(self.item),
                }),
            );
        }
        cx.notify();
    }

    fn select(&mut self, item: usize, cx: &mut Context<Self>) {
        let Some(chart) = self.chart.clone() else {
            return;
        };
        if self.item == Some(item) {
            return;
        }
        self.item = Some(item);
        report::event(
            cx,
            "chart_step",
            serde_json::json!({
                "chart": chart.kind(),
                "item": item,
                "label": chart.card(item).map(|c| c.spoken()),
                "scheduled": chart.scheduled_days().contains(&item),
                "drawn": self.where_drawn(Some(item)),
            }),
        );
        cx.notify();
    }

    /// Enter on the focused item, or a click on one: in pick mode the item is asked about;
    /// otherwise the page hears which day or bar was opened.
    pub fn open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_item(true, window, cx);
    }

    /// [`Self::open`]; `may_pin` false for a tap, which never pins (#36, as on the web: a pin
    /// would stop a finger scrubbing along the line).
    fn open_item(&mut self, may_pin: bool, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(chart), Some(item)) = (self.chart.clone(), self.item) else {
            return;
        };
        if let Some(kind) = agent_panel::take_pick(cx) {
            let anchor = self.anchor_for(item);
            agent_panel::ask(kind, anchor.into_iter().collect(), window, cx);
            return;
        }
        let Some(opened) = chart.opened(item) else {
            return;
        };
        // A day with a card stays open; any other day lets the pointer go again (#36). On a
        // chart that marks no scheduled days nothing pins.
        self.set_pinned(may_pin && chart.pins(item), cx);
        report::event(
            cx,
            "chart_opened",
            serde_json::json!({
                "chart": chart.kind(),
                "item": item,
                "opened": match &opened {
                    Opened::Day(d) => d.as_str().to_string(),
                    Opened::Category(c) => c.clone(),
                    Opened::EverythingElse => "everything_else".into(),
                },
            }),
        );
        cx.emit(ChartEvent::Opened(opened));
    }

    fn anchor_for(&self, item: usize) -> Option<Anchor> {
        let chart = self.chart.as_ref()?;
        let card = chart.card(item)?;
        let label = format!("{}: {}", chart.title(), card.spoken());
        Some(Anchor {
            api: chart_anchor(chart, item, &label)?,
            label,
        })
    }

    /// The focused day as the agent's anchor, while the chart has focus (L5).
    pub fn anchor(&self, window: &Window, cx: &App) -> Option<Anchor> {
        if !self.focus.contains_focused(window, cx) {
            return None;
        }
        self.anchor_for(self.item?)
    }

    /// A click on the plot opens the day (or bar) under the pointer.
    fn click(&mut self, event: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        // While a card is pinned the pointer reads no day, so the click's own position says
        // which day it is on (a scheduled day within 12 px, as hovering does).
        let under = if self.pinned {
            match event {
                ClickEvent::Keyboard(_) => None,
                _ => self.day_at(event.position()),
            }
        } else {
            self.shared.hovered.get()
        };
        if let Some(i) = under {
            let steps = self.chart.as_ref().map(|c| c.steps()).unwrap_or_default();
            // A point that is not a step (today's balance before the forecast's day 0) opens
            // as its step, the later point on the same day.
            let item = steps.iter().copied().find(|s| *s >= i).unwrap_or(i);
            self.select(item, cx);
        }
        // GPUI 0.3.16 delivers a tap as a mouse press on Linux (where a touch reaches the app
        // at all), so only a tap it names as one is told apart (DESIGN.md §9).
        self.open_item(!matches!(event, ClickEvent::Touch(_)), window, cx);
    }

    /// The day a window position reads on a dated chart (the snap of #36).
    fn day_at(&self, at: gpui::Point<gpui::Pixels>) -> Option<usize> {
        let chart = self.chart.as_ref()?;
        if !matches!(&**chart, Chart::Balance(_) | Chart::NetWorth(_)) {
            return self.shared.hovered.get();
        }
        let origin = self.shared.bounds.get()?.origin;
        let xs: Vec<f32> = self
            .shared
            .layout
            .borrow()
            .centres
            .iter()
            .map(|c| c.x.as_f32())
            .collect();
        super::geometry::snap(&xs, (at.x - origin.x).as_f32(), &chart.scheduled_days())
    }

    fn range_buttons(&self, chart: &Chart, cx: &mut Context<Self>) -> Option<gpui::Div> {
        let (offered, answered): (Vec<String>, Option<String>) = match chart {
            Chart::Balance(b) => (b.ranges.clone(), b.history.clone()),
            Chart::NetWorth(n) => (n.ranges.clone(), Some(n.range.clone())),
            _ => return None,
        };
        let kind = chart.kind();
        let mut row = div()
            .flex()
            .flex_wrap()
            .min_w_0()
            .max_w_full()
            .items_center()
            .gap_1();
        // Only the windows the history covers, in ladder order; none when there is one.
        let offered: Vec<&str> = HISTORY_RANGES
            .iter()
            .copied()
            .filter(|r| offered.iter().any(|o| o == r))
            .collect();
        if offered.len() > 1 {
            let mut segments = Vec::new();
            for r in offered {
                let id = format!("chart-{kind}-history-{r}");
                let label = words::history_label(r);
                let selected = answered.as_deref() == Some(r);
                let name: SharedString = format!("History {}", words::history_phrase(r)).into();
                segments.push((
                    selected,
                    div()
                        .flex_shrink_0()
                        .debug_selector({
                            let id = id.clone();
                            move || id.clone()
                        })
                        .child(
                            controls::segment(id, label, selected, cx)
                                .accessibility_label(name)
                                .map(|b| {
                                    ui::on_press(
                                        b,
                                        Self::pressed(cx, move |this, cx| {
                                            let next = this.request.with_history(r);
                                            this.load(next, cx);
                                        }),
                                    )
                                }),
                        )
                        .into_any_element(),
                ));
            }
            row = row.child(controls::segment_tray(segments, cx));
        }
        if let Chart::Balance(b) = chart
            && !self.no_forecast
        {
            row = row.child(
                div()
                    .px_1()
                    .text_xs()
                    .text_color(hsla(tokens(cx).text_secondary))
                    .child("Forecast"),
            );
            let mut segments = Vec::new();
            for days in FORECAST_RANGES {
                let id = format!(
                    "chart-{kind}-forecast-{}",
                    days.map_or("off".to_string(), |d| d.to_string())
                );
                let selected = b.forecast == days;
                let name: SharedString = match days {
                    None => "Forecast off".into(),
                    Some(d) => format!("Forecast {}", words::forecast_phrase(d)).into(),
                };
                segments.push((
                    selected,
                    div()
                        .flex_shrink_0()
                        .debug_selector({
                            let id = id.clone();
                            move || id.clone()
                        })
                        .child(
                            controls::segment(id, words::forecast_label(days), selected, cx)
                                .accessibility_label(name)
                                .map(|b| {
                                    ui::on_press(
                                        b,
                                        Self::pressed(cx, move |this, cx| {
                                            let next = this.request.with_forecast(days);
                                            this.load(next, cx);
                                            cx.emit(ChartEvent::Forecast(days));
                                        }),
                                    )
                                }),
                        )
                        .into_any_element(),
                ));
            }
            row = row.child(controls::segment_tray(segments, cx));
        }
        Some(row)
    }
}

/// An error that ends the sign-in (or the trust in the server): no second read is tried.
fn ends_the_sign_in(e: &NetError) -> bool {
    matches!(
        e,
        NetError::InvalidGrant(_) | NetError::Unauthorized | NetError::IdentityChanged { .. }
    )
}

fn request_kind(r: &Request) -> &'static str {
    match r {
        Request::Balance { .. } => "balance",
        Request::NetWorth { .. } => "net-worth",
        Request::Spending { .. } => "spending",
        Request::Budget { .. } => "budget",
    }
}

impl Focusable for ChartView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl ChartView {
    /// One legend key: its swatch and words, its hint on hover and focus (L57).
    fn legend_key(
        &self,
        k: super::model::LegendKey,
        palette: &Palette,
        window: &Window,
        cx: &Context<Self>,
    ) -> gpui::AnyElement {
        use super::model::LegendSwatch;
        let swatch = match k.swatch {
            LegendSwatch::Line(super::model::Swatch::Band) => div()
                .w(px(16.0))
                .h(px(10.0))
                .rounded(px(2.0))
                .bg(palette.swatch(super::model::Swatch::Band)),
            LegendSwatch::Line(
                sw @ (super::model::Swatch::Forecast | super::model::Swatch::PutIn),
            ) => {
                let colour = palette.swatch(sw);
                div()
                    .w(px(16.0))
                    .flex()
                    .gap(px(2.0))
                    .children((0..3).map(move |_| div().w(px(4.0)).h(px(2.0)).bg(colour)))
            }
            LegendSwatch::Line(sw) => div().w(px(16.0)).h(px(2.0)).bg(palette.swatch(sw)),
            // The budget bar's parts and marks, drawn as the bars draw them.
            LegendSwatch::Part(part) => {
                use super::model::BarPart;
                let colour = match part {
                    BarPart::Track => palette.border.opacity(0.6),
                    BarPart::Actual => palette.accent,
                    BarPart::Scheduled => palette.accent.opacity(0.35),
                    BarPart::Over => palette.negative,
                    BarPart::Projected => palette.warning.opacity(0.55),
                };
                div()
                    .w(px(16.0))
                    .h(px(10.0))
                    .rounded(px(2.0))
                    .bg(colour)
                    .when(part == BarPart::Track, |d| {
                        d.border_1().border_color(palette.secondary.opacity(0.35))
                    })
            }
            LegendSwatch::Tick(tick) => div().w(px(2.0)).h(px(12.0)).bg(match tick {
                super::model::BarTick::Pace => palette.warning,
                super::model::BarTick::End => palette.text,
            }),
        };
        // A key without a hint (a brokerage account's "Value") is a plain label.
        if k.hint.is_empty() {
            return div()
                .id(SharedString::from(format!("chart-legend-{}", k.id)))
                .role(Role::Label)
                .aria_label(k.label.clone())
                .flex()
                .items_center()
                .gap(px(6.0))
                .child(swatch)
                .child(k.label.clone())
                .into_any_element();
        }
        ui::hinted(
            format!("chart-legend-{}", k.id),
            &self.legend_focus[k.id],
            k.hint.clone(),
            window,
            cx,
        )
        .role(Role::Label)
        .aria_label(k.label.clone())
        .flex()
        .items_center()
        .gap(px(6.0))
        .child(swatch)
        .child(k.label.clone())
        .into_any_element()
    }
}

impl Render for ChartView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = tokens(cx);
        let palette = Palette::new(&t);
        let kind = request_kind(&self.request);
        let focused = self.focus.contains_focused(window, cx);
        let chart = self.chart.clone();
        let title: SharedString = self.title.clone().unwrap_or_else(|| {
            chart
                .as_ref()
                .map_or(
                    match &self.request {
                        Request::Balance { .. } => "Balance",
                        Request::NetWorth { .. } => "Net worth",
                        Request::Spending { .. } => "Spending by category",
                        Request::Budget { .. } => "Budget against actual",
                    },
                    |c| c.title(),
                )
                .into()
        });
        let tone = |tone: Tone| palette.tone(tone).unwrap_or(palette.text);

        // The compact chart with its figures beside the plot keeps its card tight, so it fits
        // over a register's eight rows (#81).
        let tight = self.tiles_beside && self.plot_height.is_some();
        let mut card = div()
            .id(SharedString::from(format!("chart-{kind}")))
            .min_w_0()
            .max_w_full()
            .role(Role::Group)
            .aria_label(title.clone())
            .flex()
            .flex_col()
            .when(!tight, |d| d.gap_2().p_3())
            .when(tight, |d| d.gap_1().px_3().py_2())
            .rounded_md()
            .border_1()
            .border_color(hsla(t.border))
            .bg(hsla(t.raised))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(
                        ui::heading(format!("chart-{kind}-title"), 2, title.clone())
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .flex_1(),
                    )
                    .when_some(
                        chart.as_ref().and_then(|c| self.range_buttons(c, cx)),
                        |d, b| d.child(b),
                    ),
            );

        let Some(chart) = chart else {
            let words = match (&self.error, self.loading) {
                (Some(e), _) => format!("Could not load the chart: {e}"),
                (None, true) => "Loading the chart…".to_string(),
                (None, false) => "The chart appears once you are signed in.".to_string(),
            };
            // The chart's focus has a home while it loads, so a page that opens on its chart
            // (the Overview) keeps the focus, and the keys, until the read arrives.
            return card.child(
                div()
                    .id(SharedString::from(format!("chart-{kind}-state")))
                    .track_focus(&self.focus)
                    .rounded_md()
                    .border_2()
                    .border_color(ui::focus_border(focused, cx))
                    .role(Role::Status)
                    .aria_label(words.clone())
                    .text_sm()
                    .text_color(hsla(t.text_secondary))
                    .child(words),
            );
        };

        // A short window (a laptop, a tiled half screen) gets the compact card: each tile on
        // one line, the notes as one small paragraph, a lower plot.
        let short = self.plot_height.is_some() || window.viewport_size().height < px(SHORT_WINDOW);

        // The tiles above the plot, or in a column beside it.
        let beside = self.tiles_beside && self.plot_height.is_some();
        let tiles = div()
            .flex()
            .when(!beside, |d| d.flex_wrap().gap_x_6().gap_y_1())
            .when(beside, |d| {
                d.flex_col().gap_2().w(gpui::rems(16.)).flex_shrink_0()
            })
            .children(chart.tiles().into_iter().map(|tile| {
                // Bounded by the card, so a long value (a large text size, a narrow window)
                // wraps instead of running past the card's edge.
                div()
                    .flex()
                    .min_w_0()
                    .max_w_full()
                    .when(!short || beside, |d| d.flex_col())
                    .when(short && !beside, |d| {
                        d.flex_wrap().items_baseline().gap_x_2()
                    })
                    .child(
                        div()
                            .text_xs()
                            .text_color(hsla(t.text_secondary))
                            .child(tile.label),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .max_w_full()
                            .text_color(tone(tile.tone))
                            .when(beside, |d| d.font_weight(gpui::FontWeight::SEMIBOLD))
                            .child(tile.value),
                    )
                    .when_some(tile.detail, |d, (words, t)| {
                        d.child(div().text_xs().text_color(tone(t)).child(words))
                    })
            }));
        let mut tiles = Some(tiles);
        if !beside {
            card = card.child(tiles.take().unwrap_or_else(div));
        }

        if let Some((words, warn)) = self.line.clone() {
            card = card.child(
                div()
                    .id(SharedString::from(format!("chart-{kind}-line")))
                    .text_sm()
                    .text_color(if warn {
                        palette.negative
                    } else {
                        palette.secondary
                    })
                    .child(words),
            );
        }

        // Nothing to draw: the web's sentence for this chart in place of the plot, never an
        // empty plot or a row of empty bars. The focus keeps its home, as while loading.
        if let Some(words) = self.empty_words() {
            return card.children(tiles.take()).child(
                div()
                    .id(SharedString::from(format!("chart-{kind}-empty")))
                    .track_focus(&self.focus)
                    .rounded_md()
                    .border_2()
                    .border_color(ui::focus_border(focused, cx))
                    .role(Role::Status)
                    .aria_label(words.clone())
                    .py_4()
                    .text_sm()
                    .text_color(palette.secondary)
                    .child(words),
            );
        }

        // The plot: a focusable list of days (or bars), named by the summary.
        let steps = chart.steps();
        let item = self.item;
        let height = match &*chart {
            // A share of the window, so a short window keeps room for what is under the chart;
            // the row of scheduled days adds its own height (#36).
            c @ (Chart::Balance(_) | Chart::NetWorth(_)) => {
                let share = if short { 0.15 } else { 0.2 };
                // At least room for the value axis' three labels and the date axis.
                self.plot_height.unwrap_or_else(|| {
                    (window.viewport_size().height.as_f32() * share).clamp(140., 200.)
                }) + LinePlot::extra_height(c)
            }
            c => BarPlot::height(c),
        };
        let pinned = self.pinned;
        let plot_id = SharedString::from(format!("chart-{kind}-plot"));
        let plot: gpui::AnyElement = match &*chart {
            Chart::Balance(_) | Chart::NetWorth(_) => LinePlot::new(
                plot_id.clone(),
                chart.clone(),
                palette,
                // A pinned card shows whether the chart has the focus or not (#36).
                item.filter(|_| focused || pinned),
                self.shared.clone(),
            )
            .pinned(pinned)
            .into_any_element(),
            _ => BarPlot::new(
                plot_id.clone(),
                chart.clone(),
                palette,
                item.filter(|_| focused),
                self.shared.clone(),
            )
            .into_any_element(),
        };
        let layout = self.shared.layout.borrow().clone();
        let point_node = item.and_then(|i| {
            let card = chart.card(i)?;
            let pos = steps.iter().position(|s| *s == i)?;
            let centre = layout.centres.get(i).copied();
            let band = layout.bands.get(i).copied();
            Some(
                div()
                    .id(SharedString::from(format!("chart-{kind}-point")))
                    .role(Role::ListBoxOption)
                    .aria_label(card.spoken())
                    .aria_position_in_set(pos + 1)
                    .aria_size_of_set(steps.len())
                    // Selected, and the active item, only while the chart has the focus: a chart that loads
                    // must not pull a screen reader's focus away from where the person is.
                    .aria_selected(focused)
                    .when(focused, |d| d.aria_active_descendant())
                    .absolute()
                    .map(|d| match (band, centre) {
                        (Some((top, h)), _) => d.left_0().w_full().top(px(top)).h(px(h)),
                        (None, Some(c)) => d.top_0().h_full().left(c.x - px(1.)).w(px(2.)),
                        _ => d.top_0().left_0().size(px(1.)),
                    })
                    .on_click(cx.listener(|this, _, window, cx| {
                        // The plot behind it would open the day a second time.
                        cx.stop_propagation();
                        window.focus(&this.focus, cx);
                        this.open(window, cx);
                    }))
                    .on_a11y_action(AccessibleAction::Focus, {
                        let this = cx.entity().downgrade();
                        move |_, window, cx| {
                            this.update(cx, |this, cx| window.focus(&this.focus, cx))
                                .ok();
                        }
                    }),
            )
        });
        let plot_box = div()
            .id(SharedString::from(format!("chart-{kind}-days")))
            .debug_selector(move || format!("chart-{kind}-days"))
            .role(Role::ListBox)
            .aria_label(chart.summary())
            .track_focus(&self.focus)
            .tab_stop(true)
            .key_context(KEY_CONTEXT)
            .on_action(cx.listener(|this, _: &NextDay, _, cx| this.step_by(1, cx)))
            .on_action(cx.listener(|this, _: &PrevDay, _, cx| this.step_by(-1, cx)))
            .on_action(cx.listener(|this, _: &SelectNext, _, cx| this.step_by(1, cx)))
            .on_action(cx.listener(|this, _: &SelectPrev, _, cx| this.step_by(-1, cx)))
            .on_action(
                cx.listener(|this, _: &SelectPageDown, _, cx| this.step_by(PAGE as isize, cx)),
            )
            .on_action(
                cx.listener(|this, _: &SelectPageUp, _, cx| this.step_by(-(PAGE as isize), cx)),
            )
            .on_action(cx.listener(|this, _: &SelectFirst, _, cx| this.step_by(isize::MIN / 2, cx)))
            .on_action(cx.listener(|this, _: &SelectLast, _, cx| this.step_by(isize::MAX / 2, cx)))
            .on_action(cx.listener(|this, _: &OpenItem, window, cx| this.open(window, cx)))
            .on_action(cx.listener(|this, _: &NextScheduled, _, cx| this.scheduled_by(true, cx)))
            .on_action(cx.listener(|this, _: &PrevScheduled, _, cx| this.scheduled_by(false, cx)))
            // Esc lets go of a pinned card; otherwise it is the window's (#36).
            .on_action(cx.listener(|this, _: &Dismiss, _, cx| {
                if this.pinned {
                    this.set_pinned(false, cx);
                } else {
                    cx.propagate();
                }
            }))
            // A press anywhere else lets go of a pinned card (#36).
            .on_mouse_down_out(cx.listener(|this, _, _, cx| this.set_pinned(false, cx)))
            .on_click(cx.listener(|this, event, window, cx| this.click(event, window, cx)))
            .on_a11y_action(AccessibleAction::Focus, {
                let this = cx.entity().downgrade();
                move |_, window, cx| {
                    this.update(cx, |this, cx| window.focus(&this.focus, cx))
                        .ok();
                }
            })
            .relative()
            .w_full()
            .h(px(height))
            .rounded_md()
            .border_2()
            .border_color(ui::focus_border(focused, cx))
            .cursor_pointer()
            .when(self.loading, |d| d.opacity(0.5))
            .child(plot)
            .when_some(point_node, |d, n| d.child(n));
        // Alerts, the Could dip line, the legend (purser#1490, decision 416) and any error under
        // the plot.
        let notes = chart.notes();
        let dip = chart.could_dip().map(|(line, hint)| {
            ui::hinted(
                "chart-could-dip",
                &self.legend_focus["dip"],
                hint,
                window,
                cx,
            )
            .role(Role::Label)
            .aria_label(line.clone())
            .text_sm()
            .font_weight(gpui::FontWeight::MEDIUM)
            .text_color(palette.warning)
            .child(line)
        });
        let legend = chart.legend();
        let legend_row = (!legend.is_empty()).then(|| {
            div()
                .id(SharedString::from(format!("chart-{kind}-legend")))
                .role(Role::Group)
                .aria_label("Chart legend")
                .flex()
                .flex_wrap()
                .items_center()
                .gap_x_4()
                .gap_y_1()
                .text_xs()
                .text_color(palette.secondary)
                .children(
                    legend
                        .into_iter()
                        .map(|k| self.legend_key(k, &palette, window, cx)),
                )
        });
        let notes_row = div()
            .flex()
            .when(!short, |d| d.flex_col().gap_1().text_sm())
            .when(short, |d| d.flex_wrap().gap_x_2().text_xs())
            .children(notes.into_iter().map(|n| {
                div()
                    // A long note wraps inside the card, whichever layout.
                    .max_w_full()
                    .text_color(palette.warning)
                    .child(n)
            }))
            .children(dip)
            .children(legend_row)
            .when_some(self.forecast_error.clone(), |d, e| {
                d.child(
                    div()
                        .text_color(palette.negative)
                        .child(format!("Could not load the forecast: {e}")),
                )
            })
            .when_some(self.error.clone(), |d, e| {
                d.child(
                    div()
                        .id(SharedString::from(format!("chart-{kind}-error")))
                        .role(Role::Status)
                        .aria_label(format!("Could not load the chart: {e}"))
                        .text_color(palette.negative)
                        .child(format!("Could not load the chart: {e}")),
                )
            });
        match tiles.take() {
            // Beside: the figures at the left; the plot, its legend and the page's footer (the
            // account page's "Upcoming and estimate details") at the right.
            Some(tiles) => card.child(
                div().flex().items_start().gap_4().child(tiles).child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(plot_box)
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap_x_4()
                                .child(notes_row)
                                .children(self.footer.clone()),
                        ),
                ),
            ),
            None => card
                .child(plot_box)
                .child(notes_row)
                .children(self.footer.clone()),
        }
    }
}

/// The server's anchor for one day or bar of a chart (L5, L36): the chart the web anchors, with
/// the focused day as its range, or the focused bar's category. A budget bar of a month or year
/// is that budget line.
pub fn chart_anchor(chart: &Chart, item: usize, label: &str) -> Option<ApiAnchor> {
    let day = |d: &Day| serde_json::json!({"start": d.as_str(), "end": d.as_str()});
    let span = |a: &Day, b: &Day| serde_json::json!({"start": a.as_str(), "end": b.as_str()});
    let label = Some(label.to_string());
    Some(match chart {
        Chart::Balance(b) => {
            let p = b.points.get(item)?;
            ApiAnchor::Chart {
                fields: Default::default(),
                chart: if p.forecast {
                    "forecast"
                } else {
                    "balance_history"
                }
                .into(),
                range: day(&p.date),
                account_id: Some(b.account_id.clone()),
                budget_id: None,
                category: None,
                series: None,
                label,
            }
        }
        Chart::NetWorth(n) => ApiAnchor::Chart {
            fields: Default::default(),
            chart: "net_worth".into(),
            range: day(&n.points.get(item)?.date),
            account_id: None,
            budget_id: None,
            category: None,
            series: None,
            label,
        },
        Chart::Spending(s) => ApiAnchor::Chart {
            fields: Default::default(),
            chart: "spending".into(),
            range: span(&s.start, &s.end),
            account_id: None,
            budget_id: None,
            category: match chart.opened(item)? {
                Opened::Category(c) => Some(c),
                _ => None,
            },
            series: None,
            label,
        },
        Chart::Budget(b) => {
            let bar = b.groups.iter().flat_map(|g| &g.bars).nth(item)?;
            match b.period.as_deref().filter(|p| budget_period(p)) {
                Some(period) => ApiAnchor::BudgetLine {
                    budget_id: b.budget_id.clone(),
                    category: bar.category.clone(),
                    period: period.to_string(),
                    label,
                },
                None => ApiAnchor::Chart {
                    fields: Default::default(),
                    chart: "budget".into(),
                    range: span(&b.start, &b.end),
                    account_id: None,
                    budget_id: Some(b.budget_id.clone()),
                    category: Some(bar.category.clone()),
                    series: None,
                    label,
                },
            }
        }
    })
}

/// A budget line's period as the server takes it: `YYYY` or `YYYY-MM`.
fn budget_period(p: &str) -> bool {
    let b = p.as_bytes();
    let digits = |r: std::ops::Range<usize>| b[r].iter().all(u8::is_ascii_digit);
    match b.len() {
        4 => digits(0..4),
        7 => {
            digits(0..4)
                && b[4] == b'-'
                && digits(5..7)
                && p[5..7].parse::<u8>().is_ok_and(|m| (1..=12).contains(&m))
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use crate::live::driver::State;

    fn chart(cx: &mut gpui::TestAppContext) -> Entity<ChartView> {
        cx.update(|cx| {
            live::init(cx);
            drop(live::stand_in(State::Open, cx));
            let state = cx.new(|_| AppState::new(Config::default()));
            cx.new(|cx| {
                let mut chart = ChartView::new(Request::NetWorth { range: None }, state, cx);
                chart.load(Request::NetWorth { range: None }, cx);
                chart
            })
        })
    }

    /// Issue #173: the server could not be reached, then is back.
    #[gpui::test]
    fn a_chart_that_lost_the_server_reads_again_when_it_is_back(cx: &mut gpui::TestAppContext) {
        let chart = chart(cx);
        let asked = |cx: &mut gpui::TestAppContext| chart.read_with(cx, |c, _| c.generation);
        let first = asked(cx);
        cx.update(|cx| drop(live::stand_in(State::Reconnecting("lost".into()), cx)));
        chart.update(cx, |c, cx| {
            c.failed(NetError::Unreachable("gone".into()), cx)
        });
        cx.run_until_parked();
        assert_eq!(asked(cx), first, "nothing to ask while it is away");
        cx.update(|cx| drop(live::stand_in(State::Open, cx)));
        cx.run_until_parked();
        assert_eq!(asked(cx), first + 1);
        // The words stay until the chart is here.
        chart.read_with(cx, |c, _| {
            assert!(c.error().unwrap().starts_with("Purser could not"))
        });

        // An outage the socket outlived: at the polling interval.
        chart.update(cx, |c, cx| {
            c.failed(NetError::Unreachable("gone".into()), cx)
        });
        cx.executor().advance_clock(live::protocol::POLL_INTERVAL);
        cx.run_until_parked();
        assert_eq!(asked(cx), first + 2);

        // A refusal is the server's answer.
        chart.update(cx, |c, cx| c.failed(NetError::Status(500, "no".into()), cx));
        cx.executor()
            .advance_clock(2 * live::protocol::POLL_INTERVAL);
        cx.run_until_parked();
        assert_eq!(asked(cx), first + 2);
    }

    #[gpui::test]
    fn an_outage_that_is_over_is_not_told(cx: &mut gpui::TestAppContext) {
        let chart = chart(cx);
        let first = chart.read_with(cx, |c, _| c.generation);
        cx.update(|cx| {
            drop(live::stand_in(State::Reconnecting("lost".into()), cx));
            drop(live::stand_in(State::Open, cx));
        });
        chart.update(cx, |c, cx| {
            c.failed(NetError::Unreachable("gone".into()), cx);
            assert!(c.error().is_none());
        });
        cx.run_until_parked();
        chart.read_with(cx, |c, _| {
            assert_eq!(c.generation, first + 1);
            assert!(c.error().is_none());
        });
    }
}
