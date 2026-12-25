//! The loan payoff chart (DESIGN.md §9; the web's `components/loans/LoanPayoffCard.tsx`): the
//! balance owed and the interest paid over the life of a loan, as the server's payoff read
//! (`GET /accounts/{id}/payoff`) sends them: what was recorded up to today, then your schedule,
//! the required payments, a what-if when one is asked, and the original schedule.
//!
//! A chart like the others: a value axis, a legend that names each line, and a keyboard list
//! of the sampled days (← →, j k, Page Up and Down a year, Home and End) with the same day card
//! on hover and on the focused day. A past day opens that month in the register (Enter or a
//! click), as the web's chart does. The app computes no figure: every value on the card is a
//! point of the read.

use super::{
    axis,
    draw::Palette,
    geometry::{self, Frame, XScale, YScale, nearest},
    read::{Day, Money},
    view::KEY_CONTEXT,
    words,
};
use crate::appearance::tokens;
use crate::commands::{
    NextDay, OpenItem, PrevDay, SelectFirst, SelectLast, SelectNext, SelectPageDown, SelectPageUp,
    SelectPrev,
};
use crate::ui;
use gpui::{
    AccessibleAction, AnyElement, App, Bounds, Context, Div, ElementId, EventEmitter, FocusHandle,
    Hsla, IntoElement, PathBuilder, Pixels, Point, Render, Role, SharedString, TextAlign, Window,
    div, point, prelude::*, px,
};
use gpui_component::plot::label::{PlotLabel, Text};
use gpui_component::plot::tooltip::{CrossLine, Dot, Tooltip};
use gpui_component::plot::{AxisText, Plot, PlotAxis, PlotElement, PlotHover, TooltipState};
use rust_decimal::Decimal;
use serde_json::Value;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// One of the chart's lines, in the web's words and dashes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Series {
    History,
    Scheduled,
    Required,
    WhatIf,
    Original,
}

impl Series {
    /// The web's name for the line (`STYLE` in `LoanPayoffCard.tsx`).
    pub fn label(self) -> &'static str {
        match self {
            Series::History => "Recorded",
            Series::Scheduled => "Your schedule",
            Series::Required => "Required payments",
            Series::WhatIf => "What-if",
            Series::Original => "Original schedule",
        }
    }

    /// The read's key for the curve (`curves.{key}`); the history is `history`.
    fn key(self) -> &'static str {
        match self {
            Series::History => "history",
            Series::Scheduled => "scheduled",
            Series::Required => "required",
            Series::WhatIf => "what_if",
            Series::Original => "original",
        }
    }

    /// The dash pattern, as the web's: solid recorded, long dashes for your schedule, short for
    /// the required payments, dash-dot for the what-if, dots for the original schedule.
    pub fn dash(self) -> &'static [f32] {
        match self {
            Series::History => &[],
            Series::Scheduled => &[9., 3.],
            Series::Required => &[5., 3.],
            Series::WhatIf => &[4., 2., 1., 2.],
            Series::Original => &[1.5, 3.],
        }
    }
}

/// One curve of the read: its days with the balance owed and the interest paid to that day.
#[derive(Clone, Debug)]
pub struct Curve {
    pub series: Series,
    pub days: Vec<Day>,
    pub balance: Vec<Money>,
    pub interest: Vec<Money>,
    /// The curve's projected payoff (none for the history).
    pub payoff: Option<Day>,
}

impl Curve {
    fn parse(series: Series, points: &Value, payoff: Option<&str>) -> Option<Curve> {
        let mut c = Curve {
            series,
            days: vec![],
            balance: vec![],
            interest: vec![],
            payoff: payoff.and_then(Day::parse),
        };
        for p in points.as_array()? {
            c.days.push(Day::parse(p["date"].as_str()?)?);
            c.balance.push(Money::parse(p["balance_owed"].as_str()?)?);
            c.interest
                .push(Money::parse(p["cumulative_interest"].as_str()?)?);
        }
        (!c.days.is_empty()).then_some(c)
    }

    /// The curve's point on `day`: its last sample on or before it, or (past its payoff) its
    /// closing sample; `None` before it starts or after it ends without a payoff.
    fn on(&self, day: &Day) -> Option<usize> {
        let last = self.days.len() - 1;
        if self.payoff.as_ref().is_some_and(|p| day > p) && last > 0 {
            return Some(last);
        }
        if day > &self.days[last] {
            return None;
        }
        self.days.iter().rposition(|d| d <= day)
    }

    /// Ends at its payoff: a dot marks the day (not on the original schedule, as the web).
    fn ends_at_payoff(&self) -> bool {
        self.series != Series::Original
            && self.days.len() > 1
            && self.payoff.as_ref() == self.days.last()
    }
}

/// The payoff read as the chart draws it.
#[derive(Clone, Debug)]
pub struct Payoff {
    pub as_of: Day,
    pub currency: String,
    pub curves: Vec<Curve>,
    /// Every sampled day of every curve, ascending: the chart's list.
    pub days: Vec<Day>,
}

impl Payoff {
    /// The read's curves (the scheduled one only where the loan has a payment schedule, as the
    /// web's comparison); `None` when it has nothing to draw.
    pub fn parse(v: &Value) -> Option<Payoff> {
        let as_of = Day::parse(v["as_of"].as_str()?)?;
        let mut curves = vec![];
        if let Some(c) = Curve::parse(Series::History, &v["history"], None) {
            curves.push(c);
        }
        for s in [
            Series::Scheduled,
            Series::Required,
            Series::WhatIf,
            Series::Original,
        ] {
            let c = &v["curves"][s.key()];
            if s == Series::Scheduled && v["has_payment_schedule"] == false {
                continue;
            }
            if let Some(c) = Curve::parse(s, &c["points"], c["projected_payoff_on"].as_str()) {
                curves.push(c);
            }
        }
        let mut days: Vec<Day> = curves.iter().flat_map(|c| c.days.clone()).collect();
        days.sort();
        days.dedup();
        (days.len() > 1).then(|| Payoff {
            as_of,
            currency: v["currency"].as_str().unwrap_or("USD").to_string(),
            curves,
            days,
        })
    }

    /// The day card for day `i`: up to today, what was recorded against the original schedule;
    /// after it, every projection (the web's `hoverRows`). Each row: the line, then its balance
    /// and the interest paid by then.
    pub fn card(&self, i: usize) -> Vec<(Series, String)> {
        let day = &self.days[i];
        let shown: &[Series] = if *day <= self.as_of {
            &[Series::History, Series::Original]
        } else {
            &[
                Series::Scheduled,
                Series::Required,
                Series::WhatIf,
                Series::Original,
            ]
        };
        shown
            .iter()
            .filter_map(|s| self.curves.iter().find(|c| c.series == *s))
            .map(|c| {
                let words = match c.on(day) {
                    Some(j) => format!(
                        "{} · {} interest",
                        c.balance[j].amount().display_in(&self.currency),
                        c.interest[j].amount().display_in(&self.currency)
                    ),
                    None => crate::kit::values::MISSING.to_string(),
                };
                (c.series, words)
            })
            .collect()
    }

    /// The card as one spoken line.
    pub fn spoken(&self, i: usize) -> String {
        let mut parts = vec![words::day(&self.days[i])];
        parts.extend(
            self.card(i)
                .into_iter()
                .map(|(s, w)| format!("{} {}", s.label(), w)),
        );
        parts.join(", ")
    }

    /// The legend's lines: each drawn series, in the web's order.
    pub fn series(&self) -> Vec<Series> {
        [
            Series::History,
            Series::Scheduled,
            Series::Required,
            Series::WhatIf,
            Series::Original,
        ]
        .into_iter()
        .filter(|s| self.curves.iter().any(|c| c.series == *s))
        .collect()
    }
}

/// What the payoff chart tells its page.
pub enum PayoffEvent {
    /// A past month was chosen: open the register on it (its first and last day).
    OpenMonth(String, String),
}

/// What the plot and its view share across frames.
#[derive(Clone, Default)]
struct Shared {
    hovered: Rc<Cell<Option<usize>>>,
    centres: Rc<RefCell<Vec<Point<Pixels>>>>,
}

/// About a year of monthly samples, for Page Up and Page Down.
const PAGE: isize = 12;

/// The chart a loan's page embeds.
pub struct PayoffPlot {
    data: Option<Rc<Payoff>>,
    selected: usize,
    focus: FocusHandle,
    shared: Shared,
}

impl EventEmitter<PayoffEvent> for PayoffPlot {}

impl PayoffPlot {
    pub fn new(cx: &mut Context<Self>) -> Self {
        PayoffPlot {
            data: None,
            selected: 0,
            focus: cx.focus_handle().tab_stop(true),
            shared: Shared::default(),
        }
    }

    /// Draw this read (a what-if adds its line); the focused day stays on the same date where
    /// it still exists, else today.
    pub fn set(&mut self, read: &Value, cx: &mut Context<Self>) {
        let was = self
            .data
            .as_ref()
            .and_then(|d| d.days.get(self.selected).cloned());
        self.data = Payoff::parse(read).map(Rc::new);
        if let Some(d) = &self.data {
            self.selected = was
                .and_then(|w| d.days.iter().position(|x| *x == w))
                .or_else(|| d.days.iter().rposition(|x| *x <= d.as_of))
                .unwrap_or(0);
        }
        cx.notify();
    }

    pub fn payoff(&self) -> Option<&Payoff> {
        self.data.as_deref()
    }

    pub fn selected(&self) -> usize {
        self.selected
    }

    fn select(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(d) = &self.data else { return };
        let index = index.min(d.days.len() - 1);
        if self.selected != index {
            self.selected = index;
            crate::report::event(
                cx,
                "chart_step",
                serde_json::json!({"chart": "payoff", "item": index, "label": d.spoken(index)}),
            );
            cx.notify();
        }
    }

    fn step_by(&mut self, by: isize, cx: &mut Context<Self>) {
        self.select(self.selected.saturating_add_signed(by), cx);
    }

    /// Open the focused day's month in the register, when it is past (the web's `onPick`).
    pub fn open(&mut self, cx: &mut Context<Self>) {
        let Some(d) = &self.data else { return };
        let day = &d.days[self.selected];
        if *day >= d.as_of {
            return;
        }
        let (y, m) = (day.year() as i32, day.month());
        let start = format!("{y:04}-{m:02}-01");
        let end = format!(
            "{y:04}-{m:02}-{:02}",
            crate::kit::values::days_in_month(y, m)
        );
        cx.emit(PayoffEvent::OpenMonth(start, end));
    }

    fn summary(d: &Payoff) -> String {
        "Loan payoff and balance history. Use the arrow keys to read balances and interest, and Enter to open a past month.".to_string()
            + &format!(
                " From {} to {}.",
                words::day(&d.days[0]),
                words::day(d.days.last().expect("two days"))
            )
    }

    fn legend(d: &Payoff, p: &Palette) -> gpui::Stateful<Div> {
        let row = |label: &'static str, interest: bool| {
            let mut r = div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_x_3()
                .gap_y_1()
                .child(
                    div()
                        .w(px(64.))
                        .text_color(p.text)
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .child(label),
                );
            for s in d.series() {
                let colour = colour(s, interest, p);
                r = r.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(swatch(s, colour))
                        .child(s.label()),
                );
            }
            r
        };
        div()
            .id("payoff-legend")
            .role(Role::Group)
            .aria_label("Chart legend")
            .flex()
            .flex_col()
            .gap_1()
            .text_xs()
            .text_color(p.secondary)
            .child(row("Balance", false))
            .child(row("Interest", true))
    }
}

/// A line's colour: the balance in the accent, the interest in the accent's hue turned (the
/// web's "loan scenario" colour beside its primary); the recorded and the what-if lines full,
/// the others lighter.
fn colour(s: Series, interest: bool, p: &Palette) -> Hsla {
    let base = if interest {
        p.asset_class("international_stocks")
    } else {
        p.accent
    };
    match s {
        Series::History | Series::WhatIf | Series::Scheduled => base,
        Series::Required => base.opacity(0.8),
        Series::Original => base.opacity(0.6),
    }
}

/// A legend key drawn as the line is: solid, dashed or dotted.
fn swatch(s: Series, colour: Hsla) -> Div {
    let dash = s.dash();
    if dash.is_empty() {
        return div().w(px(22.)).h(px(2.)).bg(colour);
    }
    let (on, off) = (dash[0], dash[1]);
    let n = (24. / (on + off)).ceil().max(2.) as usize;
    div()
        .w(px(24.))
        .overflow_hidden()
        .flex()
        .gap(px(off))
        .children((0..n).map(move |_| div().flex_none().w(px(on)).h(px(2.)).bg(colour)))
}

impl Render for PayoffPlot {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = Palette::new(&tokens(cx));
        let focus = self.focus.clone();
        let focused = focus.contains_focused(window, cx);
        let Some(data) = self.data.clone() else {
            return div()
                .id("payoff-chart-empty")
                .role(Role::Status)
                .aria_label("No payoff to draw yet.")
                .py_4()
                .text_sm()
                .text_color(palette.secondary)
                .child("No payoff to draw yet.");
        };
        let selected = self.selected.min(data.days.len() - 1);
        let centre = self.shared.centres.borrow().get(selected).copied();
        let point_node = div()
            .id("payoff-chart-point")
            .role(Role::ListBoxOption)
            .aria_label(data.spoken(selected))
            .aria_position_in_set(selected + 1)
            .aria_size_of_set(data.days.len())
            .aria_selected(focused)
            .when(focused, |d| d.aria_active_descendant())
            .absolute()
            .top_0()
            .h_full()
            .map(|d| match centre {
                Some(c) => d.left(c.x - px(1.)).w(px(2.)),
                None => d.left_0().w(px(1.)),
            });
        let plot = PayoffDrawing {
            data: data.clone(),
            palette,
            focused: focused.then_some(selected),
            shared: self.shared.clone(),
            geo: None,
        };
        div()
            .id("payoff-chart")
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .id("payoff-chart-plot")
                    .debug_selector(|| "payoff-chart-plot".into())
                    .role(Role::ListBox)
                    .aria_label(Self::summary(&data))
                    .track_focus(&focus)
                    .key_context(KEY_CONTEXT)
                    .on_action(cx.listener(|this, _: &NextDay, _, cx| this.step_by(1, cx)))
                    .on_action(cx.listener(|this, _: &PrevDay, _, cx| this.step_by(-1, cx)))
                    .on_action(cx.listener(|this, _: &SelectNext, _, cx| this.step_by(1, cx)))
                    .on_action(cx.listener(|this, _: &SelectPrev, _, cx| this.step_by(-1, cx)))
                    .on_action(
                        cx.listener(|this, _: &SelectPageDown, _, cx| this.step_by(PAGE, cx)),
                    )
                    .on_action(cx.listener(|this, _: &SelectPageUp, _, cx| this.step_by(-PAGE, cx)))
                    .on_action(cx.listener(|this, _: &SelectFirst, _, cx| this.select(0, cx)))
                    .on_action(
                        cx.listener(|this, _: &SelectLast, _, cx| this.select(usize::MAX, cx)),
                    )
                    .on_action(cx.listener(|this, _: &OpenItem, _, cx| this.open(cx)))
                    // A click steps to the day under the pointer; a past day opens its month.
                    .on_click(cx.listener(|this, _, window, cx| {
                        window.focus(&this.focus, cx);
                        if let Some(i) = this.shared.hovered.get() {
                            this.select(i, cx);
                            this.open(cx);
                        }
                    }))
                    .on_a11y_action(AccessibleAction::Focus, {
                        let focus = focus.clone();
                        move |_, window, cx| window.focus(&focus, cx)
                    })
                    .relative()
                    .w_full()
                    .h(px(230.))
                    .rounded_md()
                    .border_2()
                    .border_color(ui::focus_border(focused, cx))
                    .cursor_pointer()
                    .child(plot)
                    .child(point_node),
            )
            .child(Self::legend(&data, &palette))
    }
}

/// The drawing, on `gpui-component`'s plot layer as the other dated charts.
struct PayoffDrawing {
    data: Rc<Payoff>,
    palette: Palette,
    focused: Option<usize>,
    shared: Shared,
    geo: Option<Geo>,
}

/// A curve's points: its series, then x and y for the balance and for the interest.
type Lines = Vec<(Series, Vec<(f32, f32)>, Vec<(f32, f32)>)>;

struct Geo {
    frame: Frame,
    /// x per day of the list.
    xs: Vec<f32>,
    /// Per curve: its points' x and y for the balance and the interest.
    lines: Lines,
    y: YScale,
    axis: Vec<axis::AxisLine>,
    ticks: Vec<(f32, String)>,
    today: f32,
}

impl PayoffDrawing {
    fn geometry(&self, bounds: &Bounds<Pixels>) -> Geo {
        let frame = Frame {
            left: 12.,
            top: 22.,
            width: (bounds.size.width.as_f32() - 24.).max(1.),
            height: (bounds.size.height.as_f32() - 47.).max(1.),
        };
        let d = &self.data;
        let x = XScale::new(d.days.iter().map(Day::ordinal), frame);
        let values = d.curves.iter().flat_map(|c| {
            c.balance
                .iter()
                .chain(c.interest.iter())
                .map(Money::decimal)
        });
        let (y, lo, hi) = YScale::padded(values.chain([Decimal::ZERO]), frame);
        let axis = axis::lines(lo, hi, y.y(lo) - y.y(hi), |v| {
            words::compact(v, &d.currency)
        });
        let ticks = geometry::month_ticks(&d.days[0], d.days.last().expect("two"), frame.width)
            .into_iter()
            .map(|t| (x.x(t.day), t.label))
            .collect();
        let lines = d
            .curves
            .iter()
            .map(|c| {
                let pts = |vals: &Vec<Money>| {
                    c.days
                        .iter()
                        .zip(vals)
                        .map(|(day, v)| (x.x(day.ordinal()), y.y(v.decimal())))
                        .collect::<Vec<_>>()
                };
                (c.series, pts(&c.balance), pts(&c.interest))
            })
            .collect();
        Geo {
            frame,
            xs: d.days.iter().map(|day| x.x(day.ordinal())).collect(),
            lines,
            y,
            axis,
            ticks,
            today: x.x(d.as_of.ordinal()),
        }
    }

    /// Where the card points on day `i`: the first shown line's balance that day.
    fn centre(&self, g: &Geo, i: usize) -> Point<Pixels> {
        let day = &self.data.days[i];
        let y = self
            .data
            .card(i)
            .first()
            .and_then(|(s, _)| self.data.curves.iter().find(|c| c.series == *s))
            .and_then(|c| c.on(day).map(|j| g.y.y(c.balance[j].decimal())))
            .unwrap_or(g.frame.top + g.frame.height / 2.);
        point(px(g.xs[i]), px(y))
    }

    fn dots(&self, g: &Geo, i: usize) -> Vec<Dot> {
        let day = &self.data.days[i];
        self.data
            .card(i)
            .iter()
            .filter_map(|(s, _)| self.data.curves.iter().find(|c| c.series == *s))
            .filter_map(|c| {
                let j = c.on(day)?;
                Some(
                    Dot::new(point(px(g.xs[i]), px(g.y.y(c.balance[j].decimal()))))
                        .size(px(7.))
                        .fill(colour(c.series, false, &self.palette))
                        .stroke(self.palette.surface),
                )
            })
            .collect()
    }

    fn tooltip_at(&self, i: usize, cursor: Point<Pixels>, within: gpui::Size<Pixels>) -> Tooltip {
        let mut t = Tooltip::new(cursor, within)
            .gap(px(12.))
            .title(words::day(&self.data.days[i]));
        for (s, w) in self.data.card(i) {
            t = t.row(colour(s, false, &self.palette), s.label(), w);
        }
        t
    }
}

impl IntoElement for PayoffDrawing {
    type Element = PlotElement<Self>;
    fn into_element(self) -> Self::Element {
        PlotElement::new(self)
    }
}

impl Plot for PayoffDrawing {
    fn id(&self) -> Option<ElementId> {
        Some("payoff-chart-drawing".into())
    }

    fn prepaint(
        &mut self,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<AnyElement> {
        let g = self.geometry(&bounds);
        let centres: Vec<_> = (0..g.xs.len()).map(|i| self.centre(&g, i)).collect();
        if *self.shared.centres.borrow() != centres {
            *self.shared.centres.borrow_mut() = centres;
            let view = window.current_view();
            cx.notify(view);
        }
        let mut children = Vec::new();
        if let (Some(i), None) = (self.focused, self.shared.hovered.get()) {
            let centre = self.centre(&g, i);
            let mut el = self
                .tooltip_at(i, centre, bounds.size)
                .glide(false)
                .progress(1.0)
                .cross_line(CrossLine::new(centre))
                .dots(self.dots(&g, i))
                .into_any_element();
            el.prepaint_as_root(bounds.origin, bounds.size.into(), window, cx);
            children.push(el);
        }
        self.geo = Some(g);
        children
    }

    fn paint(&mut self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
        let Some(g) = self.geo.take() else { return };
        let p = self.palette;
        let f = g.frame;
        axis::paint_grid(&g.axis, |v| g.y.y(v), &p, &bounds, window);
        PlotAxis::new()
            .x(px(f.bottom()))
            .x_label(g.ticks.iter().map(|(x, label)| {
                let align = if *x < 32. {
                    TextAlign::Left
                } else if *x > f.right() - 32. {
                    TextAlign::Right
                } else {
                    TextAlign::Center
                };
                AxisText::new(label.clone(), px(*x), p.secondary).align(align)
            }))
            .stroke(p.border)
            .paint(&bounds, window, cx);
        // Today: a dashed line with its name, as the web's.
        let mut today = PathBuilder::stroke(px(1.)).dash_array(&[px(3.), px(3.)]);
        today.move_to(bounds.origin + point(px(g.today), px(f.top - 6.)));
        today.line_to(bounds.origin + point(px(g.today), px(f.bottom())));
        if let Ok(path) = today.build() {
            window.paint_path(path, p.secondary);
        }
        PlotLabel::new(vec![
            Text::new(
                "Today",
                point(px((g.today + 4.).min(f.right() - 36.)), px(4.)),
                p.secondary,
            )
            .font_size(px(11.))
            .align(TextAlign::Left),
        ])
        .paint(&bounds, window, cx);
        for (series, balance, interest) in &g.lines {
            for (pts, is_interest) in [(balance, false), (interest, true)] {
                let width = if *series == Series::WhatIf { 2.2 } else { 1.6 };
                let mut path = PathBuilder::stroke(px(width));
                let dash = series.dash();
                if !dash.is_empty() {
                    path = path.dash_array(&dash.iter().map(|d| px(*d)).collect::<Vec<_>>());
                }
                for (k, (x, y)) in pts.iter().enumerate() {
                    let at = bounds.origin + point(px(*x), px(*y));
                    if k == 0 {
                        path.move_to(at);
                    } else {
                        path.line_to(at);
                    }
                }
                if pts.len() > 1
                    && let Ok(stroke) = path.build()
                {
                    window.paint_path(stroke, colour(*series, is_interest, &p));
                }
            }
            // The payoff day, dotted at the end of a projection.
            if let Some(c) = self.data.curves.iter().find(|c| c.series == *series)
                && c.ends_at_payoff()
                && let Some((x, y)) = balance.last()
            {
                let c = colour(*series, false, &p);
                window.paint_quad(super::draw::ring(
                    bounds.origin + point(px(*x), px(*y)),
                    7.,
                    c,
                    c,
                    1.,
                ));
            }
        }
        axis::paint_labels(
            &g.axis,
            |v| g.y.y(v),
            f.left + 2.,
            &[],
            &p,
            p.raised,
            &bounds,
            window,
            cx,
        );
        self.geo = Some(g);
    }

    fn tooltip_state(
        &self,
        position: Point<Pixels>,
        _bounds: Bounds<Pixels>,
        _cx: &App,
    ) -> Option<TooltipState> {
        let g = self.geo.as_ref()?;
        let i = nearest(&g.xs, position.x.as_f32())?;
        Some(TooltipState::new(i, self.centre(g, i), vec![]))
    }

    fn hover(&mut self, hover: Option<&PlotHover>, _window: &mut Window, _cx: &mut App) {
        self.shared
            .hovered
            .set(hover.filter(|h| h.is_hovered()).map(|h| h.state().index));
    }

    fn tooltip(
        &self,
        state: &TooltipState,
        cursor: Point<Pixels>,
        bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Option<AnyElement> {
        let g = self.geo.as_ref()?;
        Some(
            self.tooltip_at(state.index, cursor, bounds.size)
                .cross_line(CrossLine::new(state.cross_line))
                .dots(self.dots(g, state.index))
                .into_any_element(),
        )
    }
}

/// The element id of a legend key, for tests.
pub fn legend_names(p: &Payoff) -> Vec<SharedString> {
    p.series().into_iter().map(|s| s.label().into()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn read() -> Value {
        json!({
            "as_of": "2026-12-24", "currency": "USD", "has_payment_schedule": true,
            "history": [
                {"date": "2026-10-01", "balance_owed": "286554.68", "cumulative_interest": "54500.00"},
                {"date": "2026-11-01", "balance_owed": "285630.77", "cumulative_interest": "55290.00"}
            ],
            "curves": {
                "scheduled": {"projected_payoff_on": "2027-02-01", "points": [
                    {"date": "2026-12-24", "balance_owed": "284704.35", "cumulative_interest": "56065.71"},
                    {"date": "2027-02-01", "balance_owed": "0", "cumulative_interest": "56900.00"}
                ]},
                "required": {"projected_payoff_on": null, "points": [
                    {"date": "2026-12-24", "balance_owed": "284704.35", "cumulative_interest": "56065.71"},
                    {"date": "2027-01-01", "balance_owed": "283900.00", "cumulative_interest": "56800.00"}
                ]},
                "what_if": null,
                "original": {"projected_payoff_on": null, "points": [
                    {"date": "2026-10-01", "balance_owed": "290000.00", "cumulative_interest": "50000.00"}
                ]}
            }
        })
    }

    #[test]
    fn the_list_is_every_sampled_day_and_the_card_reads_the_read() {
        let p = Payoff::parse(&read()).unwrap();
        assert_eq!(p.days.len(), 5);
        assert_eq!(
            p.series(),
            [
                Series::History,
                Series::Scheduled,
                Series::Required,
                Series::Original
            ]
        );
        // A past day: what was recorded against the original schedule.
        let card = p.card(0);
        assert_eq!(
            card[0],
            (Series::History, "$286,554.68 · $54,500.00 interest".into())
        );
        assert_eq!(card[1].0, Series::Original);
        // After today: the projections; past its payoff a curve keeps its closing sample.
        let last = p.days.len() - 1;
        let card = p.card(last);
        assert_eq!(
            card[0],
            (Series::Scheduled, "$0.00 · $56,900.00 interest".into())
        );
        assert_eq!(card[1].1, crate::kit::values::MISSING);
    }

    #[test]
    fn no_schedule_leaves_its_curve_out() {
        let mut r = read();
        r["has_payment_schedule"] = json!(false);
        let p = Payoff::parse(&r).unwrap();
        assert!(!p.series().contains(&Series::Scheduled));
        assert!(Payoff::parse(&json!({"as_of": "2026-12-24"})).is_none());
    }
}
