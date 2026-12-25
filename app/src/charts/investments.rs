//! Server-sampled portfolio, performance and allocation history. A missing price or
//! benchmark splits the line rather than visually inventing continuity.
//!
//! The history is a chart like the others (DESIGN.md §9, L36): a keyboard list of days (← →,
//! j k, ↑ ↓, Page Up and Down a week, Home and End) with the same day card on hover and on the
//! focused day, a value axis, a legend naming each line, and a screen reader's summary and
//! focused day.
use super::{
    axis,
    draw::{Palette, ring},
    geometry::{self, Frame, XScale, YScale, nearest},
    read::{Day, Money},
    view::KEY_CONTEXT,
    words,
};
use crate::commands::{
    NextDay, PrevDay, SelectFirst, SelectLast, SelectNext, SelectPageDown, SelectPageUp, SelectPrev,
};
use crate::{appearance::tokens, kit::controls, report, ui};
use gpui::{
    AccessibleAction, AnyElement, App, Bounds, Context, Div, ElementId, FocusHandle, Hsla,
    IntoElement, PathBuilder, Pixels, Point, Render, Role, SharedString, TextAlign, Window, div,
    point, prelude::*, px,
};
use gpui_component::plot::tooltip::{CrossLine, Dot, Tooltip};
use gpui_component::plot::{
    AxisText, Curve, Plot, PlotAxis, PlotElement, PlotHover, TooltipState, shape::Area,
};
use rust_decimal::Decimal;
use serde_json::Value;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

fn bar_width(row: &Value) -> Option<f32> {
    // The server sends the normalized bar share separately from the
    // portfolio weight. Convert only this dimensionless layout fraction.
    use rust_decimal::prelude::ToPrimitive;
    let value: Decimal = row["bar_share"].as_str()?.parse().ok()?;
    (value > Decimal::ZERO && value <= Decimal::ONE_HUNDRED)
        .then(|| (value / Decimal::ONE_HUNDRED).to_f32())
        .flatten()
}

/// An asset class in words, as the web's `ASSET_CLASS_LABELS`.
pub fn class_label(key: &str) -> String {
    match key {
        "us_stocks" => "US stocks".into(),
        "international_stocks" => "International stocks".into(),
        "bonds" => "Bonds".into(),
        "cash" => "Cash".into(),
        "real_estate" => "Real estate".into(),
        "commodities" => "Commodities".into(),
        "crypto" => "Crypto".into(),
        "other" => "Other".into(),
        "unclassified" => "Unclassified".into(),
        k => {
            let words = k.replace('_', " ");
            let mut c = words.chars();
            c.next()
                .map(|f| f.to_uppercase().collect::<String>() + c.as_str())
                .unwrap_or_default()
        }
    }
}

pub fn allocation_bar(classes: &[Value], cx: &gpui::App) -> Div {
    let palette = Palette::new(&tokens(cx));
    let mut bar = div()
        .flex()
        .w_full()
        .h(px(16.))
        .rounded_md()
        .overflow_hidden()
        .bg(palette.border);
    let mut legend = div().flex().flex_wrap().gap_3().text_xs();
    let mut any = false;
    for class in classes {
        let Some(width) = bar_width(class) else {
            continue;
        };
        let key = class["class"].as_str().unwrap_or("unclassified");
        // One colour per class, the same on every chart (web: `lib/labels.ts`).
        let color = palette.asset_class(key);
        bar = bar.child(div().h_full().w(gpui::relative(width)).bg(color));
        legend = legend.child(
            div()
                .flex()
                .items_center()
                .gap_1()
                .child(div().size(px(9.)).rounded_full().bg(color))
                .child(format!(
                    "{} · {}%",
                    class_label(key),
                    class["bar_share"].as_str().unwrap_or_default()
                )),
        );
        any = true;
    }
    if !any {
        return div().text_sm().child("No positive allocations to chart");
    }
    div().flex().flex_col().gap_2().child(bar).child(legend)
}

// Plot like units together. Never compare a share price to a portfolio value,
// or mix the server's fractional growth with allocation shares (percent).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Value,
    Growth,
    Single,
    /// The mix over time: each class's `bar_share`, stacked to the full height (the web's
    /// `AssetMixChart`). Only the pixel positions are worked out here.
    Stacked,
}

/// What a line is, for its colour and dash.
#[derive(Clone, PartialEq, Eq)]
enum LineKind {
    /// Value, Total, Gain, Price, Growth: the accent.
    Main,
    /// "Starting value plus money added": the secondary colour, dashed (#1344).
    PutIn,
    /// The holding's own growth beside the account's.
    Security,
    /// The n-th benchmark.
    Benchmark(usize),
    /// An asset class's share: the class's colour.
    Class(String),
}

struct Line {
    mode: Mode,
    kind: LineKind,
    label: String,
    values: Vec<Option<Money>>,
    /// A stacked class's value and share each day, for the day card ("$9,149.28 · 33.4%").
    readouts: Option<Vec<(Option<String>, Option<String>)>>,
}

impl Line {
    fn readout(&self, i: usize, currency: &str) -> String {
        if let Some(r) = &self.readouts {
            let money = |v: &str| crate::kit::values::money(Some(v), currency);
            return match &r[i] {
                (Some(v), Some(share)) => format!("{} · {share}%", money(v)),
                (Some(v), None) => money(v),
                _ => "—".into(),
            };
        }
        let Some(v) = &self.values[i] else {
            return "Unavailable".into();
        };
        if self.mode == Mode::Growth {
            return words::growth_percent(v.decimal());
        }
        if matches!(self.kind, LineKind::Class(_)) {
            return words::axis_percent(v.decimal());
        }
        if self.label == "Price" {
            return v.decimal().normalize().to_string();
        }
        v.amount().display_in(currency)
    }

    /// A value on the value axis, in short form.
    fn axis_label(&self, v: Decimal, currency: &str) -> String {
        match (&self.kind, self.mode) {
            (_, Mode::Growth) => words::axis_percent(v * Decimal::ONE_HUNDRED),
            (LineKind::Class(_), _) => words::axis_percent(v),
            _ => words::compact(v, currency),
        }
    }

    fn colour(&self, p: &Palette) -> Hsla {
        match &self.kind {
            LineKind::Main => p.accent,
            LineKind::PutIn => p.secondary,
            LineKind::Security => p.positive,
            LineKind::Benchmark(n) => {
                p.asset_class(["international_stocks", "bonds", "real_estate"][n % 3])
            }
            LineKind::Class(key) => p.asset_class(key),
        }
    }

    fn dashed(&self) -> bool {
        self.kind == LineKind::PutIn
    }
}

struct Samples {
    days: Vec<Day>,
    lines: Vec<Line>,
    /// The mix over time: every line is a class's band, stacked.
    stacked: bool,
}

/// The classes in the order the stack draws them, bottom up (the web's `ASSET_CLASS_LABELS`).
const CLASS_ORDER: [&str; 9] = [
    "us_stocks",
    "international_stocks",
    "bonds",
    "cash",
    "real_estate",
    "commodities",
    "crypto",
    "other",
    "unclassified",
];

impl Samples {
    fn visible(&self, selected: usize) -> Vec<usize> {
        if self.stacked {
            return (0..self.lines.len()).collect();
        }
        let mode = self.lines[selected].mode;
        self.lines
            .iter()
            .enumerate()
            .filter(|(i, line)| *i == selected || (mode != Mode::Single && line.mode == mode))
            .map(|(i, _)| i)
            .collect()
    }

    /// The read's samples, or `None` when it has fewer than two days or no line to draw.
    fn parse(data: &Value) -> Option<Self> {
        let history = data["points"].is_array();
        let samples = data[if history { "points" } else { "series" }].as_array()?;
        if samples.len() < 2 {
            return None;
        }
        let days = samples
            .iter()
            .map(|x| Day::parse(x["date"].as_str()?))
            .collect::<Option<Vec<_>>>()?;
        let mut lines = vec![];
        let mut add = |label: String, key: String, mode: Mode, kind: LineKind| {
            let values = samples
                .iter()
                .map(|s| {
                    s.pointer(&key)
                        .and_then(Value::as_str)
                        .and_then(Money::parse)
                })
                .collect::<Vec<_>>();
            if values.iter().any(Option::is_some) {
                lines.push(Line {
                    label,
                    values,
                    mode,
                    kind,
                    readouts: None,
                })
            }
        };
        if history {
            // One band per class any day holds, in the web's class order; the day card says
            // each class's value and share.
            let mut keys: Vec<String> = samples
                .iter()
                .filter_map(|s| s["classes"].as_object())
                .flat_map(|c| c.keys().cloned())
                .collect();
            keys.sort_by_key(|k| {
                CLASS_ORDER
                    .iter()
                    .position(|c| c == k)
                    .unwrap_or(CLASS_ORDER.len())
            });
            keys.dedup();
            for key in keys {
                let values: Vec<Option<Money>> = samples
                    .iter()
                    .map(|s| {
                        s["classes"][&key]["bar_share"]
                            .as_str()
                            .and_then(Money::parse)
                            .filter(|m| m.decimal() > Decimal::ZERO)
                    })
                    .collect();
                if values.iter().all(Option::is_none) {
                    continue;
                }
                let readouts = samples
                    .iter()
                    .map(|s| {
                        let c = &s["classes"][&key];
                        (
                            c["value"].as_str().map(str::to_owned),
                            c["share"].as_str().map(str::to_owned),
                        )
                    })
                    .collect();
                lines.push(Line {
                    label: class_label(&key),
                    values,
                    mode: Mode::Stacked,
                    kind: LineKind::Class(key),
                    readouts: Some(readouts),
                });
            }
        } else {
            for (label, key) in [
                ("Value", "/value"),
                (super::model::PUT_IN_LABEL, "/put_in"),
                ("Gain", "/gain"),
                ("Price", "/price"),
            ] {
                add(
                    label.into(),
                    key.into(),
                    if matches!(key, "/value" | "/put_in") {
                        Mode::Value
                    } else {
                        Mode::Single
                    },
                    if key == "/put_in" {
                        LineKind::PutIn
                    } else {
                        LineKind::Main
                    },
                )
            }
            add(
                "Growth".into(),
                "/growth".into(),
                Mode::Growth,
                LineKind::Main,
            );
            add(
                "Security growth".into(),
                "/security_growth".into(),
                Mode::Growth,
                LineKind::Security,
            );
            if let Some(benchmarks) = data["benchmarks"].as_array() {
                for (i, b) in benchmarks.iter().enumerate() {
                    let title = b["name"]
                        .as_str()
                        .or_else(|| b["symbol"].as_str())
                        .unwrap_or("Benchmark");
                    add(
                        title.into(),
                        format!("/benchmarks/{i}/0"),
                        Mode::Value,
                        LineKind::Benchmark(i),
                    );
                    add(
                        format!("{title} growth"),
                        format!("/benchmarks/{i}/1"),
                        Mode::Growth,
                        LineKind::Benchmark(i),
                    );
                }
            }
        }
        (!lines.is_empty()).then_some(Self {
            days,
            lines,
            stacked: history,
        })
    }
}

/// What the plot and its view share across frames: the day under the pointer, where each day
/// is drawn (relative to the plot) and the plot's bounds.
#[derive(Clone, Default)]
struct Shared {
    hovered: Rc<Cell<Option<usize>>>,
    centres: Rc<RefCell<Vec<Point<Pixels>>>>,
}

/// A week of samples, for Page Up and Page Down.
const PAGE: isize = 7;

pub struct InvestmentPlot {
    /// The read's samples; `None` when it has nothing to draw ([`Self::empty`] says why).
    data: Option<Rc<Samples>>,
    empty: &'static str,
    /// The line the person chose: drawn thicker, over its area, with those of its unit.
    line: usize,
    currency: String,
    /// The focused day.
    selected: usize,
    /// Made on the first frame (the page builds the plot outside a context).
    focus: Option<FocusHandle>,
    shared: Shared,
}

impl InvestmentPlot {
    /// The plot of a history read (`points`: allocation; `series`: value and performance).
    /// `None` for an answer that is neither; a read with fewer than two days says why in the
    /// web's words instead of drawing.
    pub fn new(data: &Value, currency: String, performance: bool) -> Option<Self> {
        let history = data["points"].is_array();
        if !history && !data["series"].is_array() {
            return None;
        }
        let samples = Samples::parse(data).map(Rc::new);
        let line = samples
            .as_ref()
            .filter(|_| performance)
            .and_then(|d| {
                d.lines
                    .iter()
                    .position(|l| l.mode == Mode::Growth && l.label == "Growth")
            })
            .unwrap_or(0);
        Some(Self {
            selected: samples.as_ref().map_or(0, |d| d.days.len() - 1),
            empty: if history {
                "No mix for this period."
            } else if performance {
                "No growth line for this period."
            } else {
                "No value in this period."
            },
            line,
            currency,
            data: samples,
            focus: None,
            shared: Shared::default(),
        })
    }

    /// The sentence shown in place of the plot, when the read has nothing to draw.
    pub fn empty(&self) -> Option<&'static str> {
        self.data.is_none().then_some(self.empty)
    }

    /// The focused day's index.
    pub fn selected(&self) -> usize {
        self.selected
    }

    fn focus(&mut self, cx: &mut Context<Self>) -> FocusHandle {
        self.focus
            .get_or_insert_with(|| cx.focus_handle().tab_stop(true))
            .clone()
    }

    /// The series to draw thicker: one segmented control for the page's own lines, and a second
    /// for the benchmarks' where there are any (one of each could be a dozen segments).
    fn line_picker(&self, data: &Samples, cx: &Context<Self>) -> Div {
        let bar = |id: &str, benchmarks: bool| {
            let options: Vec<(usize, &str)> = data
                .lines
                .iter()
                .enumerate()
                .filter(|(_, l)| matches!(l.kind, LineKind::Benchmark(_)) == benchmarks)
                .map(|(i, l)| (i, l.label.as_str()))
                .collect();
            // A flex line of its own keeps the control as wide as its segments.
            (!options.is_empty()).then(|| {
                div().flex().min_w_0().child(controls::segmented(
                    id,
                    &options,
                    self.line,
                    controls::chosen(cx, |this: &mut Self, line, _, cx| {
                        this.line = line;
                        cx.notify();
                    }),
                ))
            })
        };
        div()
            .flex()
            .flex_wrap()
            .gap_2()
            .children(bar("plot-line", false))
            .children(bar("plot-benchmark", true))
    }

    fn select(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(data) = self.data.clone() else {
            return;
        };
        let index = index.min(data.days.len() - 1);
        if self.selected != index {
            self.selected = index;
            report::event(
                cx,
                "chart_step",
                serde_json::json!({
                    "chart": "investment",
                    "item": index,
                    "label": self.card(&data, index).spoken(),
                }),
            );
            cx.notify()
        }
    }

    fn step_by(&mut self, delta: isize, cx: &mut Context<Self>) {
        self.select(self.selected.saturating_add_signed(delta), cx);
    }

    /// The day card: the date, then each line shown with its swatch and value that day.
    fn card(&self, data: &Samples, i: usize) -> DayCard {
        DayCard {
            title: words::day(&data.days[i]),
            rows: data
                .visible(self.line)
                .into_iter()
                .map(|l| {
                    let line = &data.lines[l];
                    (l, line.label.clone(), line.readout(i, &self.currency))
                })
                .collect(),
        }
    }

    /// The one line a screen reader hears for the whole chart.
    fn summary(&self, data: &Samples) -> String {
        let last = data.days.len() - 1;
        if data.stacked {
            return format!(
                "Share of each asset class, {} to {}",
                words::day(&data.days[0]),
                words::day(&data.days[last]),
            );
        }
        let line = &data.lines[self.line];
        format!(
            "{}, {} to {}, {} on {}",
            line.label,
            words::day(&data.days[0]),
            words::day(&data.days[last]),
            line.readout(last, &self.currency),
            words::day(&data.days[last]),
        )
    }

    /// The legend under the plot: each line drawn, with its swatch (dashed for the money
    /// added).
    fn legend(&self, data: &Samples, palette: &Palette) -> Div {
        let mut legend = div()
            .id("investment-legend")
            .role(Role::Group)
            .aria_label("Chart legend")
            .flex()
            .flex_wrap()
            .gap_x_4()
            .gap_y_1()
            .text_xs()
            .text_color(palette.secondary);
        for index in data.visible(self.line) {
            let line = &data.lines[index];
            let colour = line.colour(palette);
            let swatch = if data.stacked {
                div().size(px(9.)).rounded_sm().bg(colour)
            } else if line.dashed() {
                div()
                    .w(px(16.))
                    .flex()
                    .gap(px(2.))
                    .children((0..3).map(move |_| div().w(px(4.)).h(px(2.)).bg(colour)))
            } else {
                div().w(px(16.)).h(px(2.)).bg(colour)
            };
            let el = div()
                .id(SharedString::from(format!("investment-legend-{index}")))
                .flex()
                .items_center()
                .gap(px(6.))
                .child(swatch)
                .child(line.label.clone());
            legend = legend.child(if line.dashed() {
                // The dashed line explains itself, as the Balance chart's key (L57).
                el.tooltip(|w, cx| {
                    gpui_component::tooltip::Tooltip::new(super::model::PUT_IN_HINT).build(w, cx)
                })
                .aria_description(super::model::PUT_IN_HINT)
            } else {
                el
            });
        }
        div().child(legend)
    }
}

/// A day's card on an investment chart: the same layout as every chart's (DESIGN.md §9).
struct DayCard {
    title: String,
    /// The line's index, its name and its value that day.
    rows: Vec<(usize, String, String)>,
}

impl DayCard {
    fn spoken(&self) -> String {
        let mut parts = vec![self.title.clone()];
        parts.extend(
            self.rows.iter().map(|(_, label, value)| {
                format!("{label} {}", crate::money::spoken(value.clone()))
            }),
        );
        parts.join(", ")
    }

    fn tooltip(
        &self,
        data: &Samples,
        palette: &Palette,
        cursor: Point<Pixels>,
        within: gpui::Size<Pixels>,
    ) -> Tooltip {
        let mut t = Tooltip::new(cursor, within)
            .gap(px(12.))
            .title(self.title.clone());
        for (index, label, value) in &self.rows {
            t = t.row(
                data.lines[*index].colour(palette),
                label.clone(),
                value.clone(),
            );
        }
        t
    }
}

impl Render for InvestmentPlot {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let short = window.viewport_size().height < px(750.);
        let palette = Palette::new(&tokens(cx));
        let focus = self.focus(cx);
        let focused = focus.contains_focused(window, cx);
        let Some(data) = self.data.clone() else {
            return div()
                .id("investment-history-empty")
                .track_focus(&focus)
                .role(Role::Status)
                .aria_label(self.empty)
                .py_4()
                .text_sm()
                .text_color(palette.secondary)
                .child(self.empty);
        };
        let selected = self.selected.min(data.days.len() - 1);
        let card = self.card(&data, selected);
        let centre = self.shared.centres.borrow().get(selected).copied();
        let point_node = div()
            .id("investment-history-point")
            .role(Role::ListBoxOption)
            .aria_label(card.spoken())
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
        let plot = HistoryPlot {
            data: data.clone(),
            line: self.line,
            currency: self.currency.clone(),
            palette,
            focused: focused.then_some(selected),
            card: focused.then_some(card),
            shared: self.shared.clone(),
            geo: None,
        };
        div()
            .id("investment-history")
            .flex()
            .flex_col()
            .gap(if short { px(4.) } else { px(8.) })
            .flex_shrink_0()
            .when(!data.stacked, |d| d.child(self.line_picker(&data, cx)))
            .child(
                div()
                    .id("investment-history-plot")
                    .debug_selector(|| "investment-history-plot".into())
                    .role(Role::ListBox)
                    .aria_label(self.summary(&data))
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
                    // A click steps to the day under the pointer and gives the chart the keys.
                    .on_click(cx.listener(|this, _, window, cx| {
                        let focus = this.focus(cx);
                        window.focus(&focus, cx);
                        if let Some(i) = this.shared.hovered.get() {
                            this.select(i, cx);
                        }
                    }))
                    .on_a11y_action(AccessibleAction::Focus, {
                        let focus = focus.clone();
                        move |_, window, cx| window.focus(&focus, cx)
                    })
                    .relative()
                    .w_full()
                    .h(px(if short { 140. } else { 190. }))
                    .rounded_md()
                    .border_2()
                    .border_color(ui::focus_border(focused, cx))
                    .cursor_pointer()
                    .child(plot)
                    .child(point_node),
            )
            .child(self.legend(&data, &palette))
    }
}

/// The drawing, on `gpui-component`'s plot layer as the other dated charts: the value axis,
/// the date axis, the chosen line's area, every line of its unit, and the card.
struct HistoryPlot {
    data: Rc<Samples>,
    line: usize,
    currency: String,
    palette: Palette,
    /// The focused day, while the chart has the focus.
    focused: Option<usize>,
    card: Option<DayCard>,
    shared: Shared,
    geo: Option<HistoryGeo>,
}

struct HistoryGeo {
    stacked: bool,
    frame: Frame,
    xs: Vec<f32>,
    /// Per visible line (index into the samples' lines): its y per day.
    ys: Vec<(usize, Vec<Option<f32>>)>,
    y: YScale,
    axis: Vec<axis::AxisLine>,
    ticks: Vec<(f32, String)>,
}

impl HistoryPlot {
    fn geometry(&self, bounds: &Bounds<Pixels>) -> HistoryGeo {
        let frame = Frame {
            left: 12.,
            top: 10.,
            width: (bounds.size.width.as_f32() - 24.).max(1.),
            height: (bounds.size.height.as_f32() - 35.).max(1.),
        };
        let data = &self.data;
        let visible = data.visible(self.line);
        let xs = XScale::new(data.days.iter().map(Day::ordinal), frame);
        let (y, lo, hi) = if data.stacked {
            // The shares fill the plot from 0% at the baseline to 100% at its top.
            (
                YScale::new([Decimal::ZERO, Decimal::ONE_HUNDRED], frame),
                Decimal::ZERO,
                Decimal::ONE_HUNDRED,
            )
        } else {
            YScale::padded(
                visible
                    .iter()
                    .flat_map(|&i| data.lines[i].values.iter().flatten().map(Money::decimal)),
                frame,
            )
        };
        let main = &data.lines[self.line];
        let axis = axis::lines(lo, hi, y.y(lo) - y.y(hi), |v| {
            main.axis_label(v, &self.currency)
        });
        let ticks = geometry::month_ticks(&data.days[0], data.days.last().unwrap(), frame.width)
            .into_iter()
            .map(|t| (xs.x(t.day), t.label))
            .collect();
        HistoryGeo {
            stacked: data.stacked,
            xs: data.days.iter().map(|d| xs.x(d.ordinal())).collect(),
            ys: visible
                .iter()
                .map(|&i| {
                    (
                        i,
                        data.lines[i]
                            .values
                            .iter()
                            .map(|v| v.as_ref().map(|v| y.y(v.decimal())))
                            .collect(),
                    )
                })
                .collect(),
            frame,
            y,
            axis,
            ticks,
        }
    }

    /// Where the card points on day `i`: the chosen line, or the plot's middle where it has no
    /// value that day.
    fn centre(g: &HistoryGeo, line: usize, i: usize) -> Point<Pixels> {
        if g.stacked {
            return point(px(g.xs[i]), px(g.frame.top));
        }
        let y =
            g.ys.iter()
                .find(|(l, _)| *l == line)
                .and_then(|(_, ys)| ys[i])
                .unwrap_or(g.frame.top + g.frame.height / 2.);
        point(px(g.xs[i]), px(y))
    }

    fn dots(&self, g: &HistoryGeo, i: usize) -> Vec<Dot> {
        if g.stacked {
            return vec![];
        }
        g.ys.iter()
            .filter_map(|(l, ys)| {
                let y = ys[i]?;
                Some(
                    Dot::new(point(px(g.xs[i]), px(y)))
                        .size(px(8.))
                        .fill(self.data.lines[*l].colour(&self.palette))
                        .stroke(self.palette.surface),
                )
            })
            .collect()
    }
}

impl HistoryPlot {
    /// Each class's band, bottom up: from the classes below it to their top plus its share.
    fn paint_stack(&self, g: &HistoryGeo, bounds: &Bounds<Pixels>, window: &mut Window) {
        let mut below = vec![Decimal::ZERO; g.xs.len()];
        for line in &self.data.lines {
            let tops: Vec<Decimal> = below
                .iter()
                .zip(&line.values)
                .map(|(b, v)| *b + v.as_ref().map_or(Decimal::ZERO, Money::decimal))
                .collect();
            let mut path = PathBuilder::fill();
            for (i, x) in g.xs.iter().enumerate() {
                let at = bounds.origin + point(px(*x), px(g.y.y(tops[i])));
                if i == 0 {
                    path.move_to(at);
                } else {
                    path.line_to(at);
                }
            }
            for (i, x) in g.xs.iter().enumerate().rev() {
                path.line_to(bounds.origin + point(px(*x), px(g.y.y(below[i]))));
            }
            path.close();
            if let Ok(band) = path.build() {
                window.paint_path(band, line.colour(&self.palette));
            }
            below = tops;
        }
    }
}

impl IntoElement for HistoryPlot {
    type Element = PlotElement<Self>;
    fn into_element(self) -> Self::Element {
        PlotElement::new(self)
    }
}

impl Plot for HistoryPlot {
    fn id(&self) -> Option<ElementId> {
        Some("investment-history-chart".into())
    }

    fn prepaint(
        &mut self,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<AnyElement> {
        let g = self.geometry(&bounds);
        let centres: Vec<_> = (0..g.xs.len())
            .map(|i| Self::centre(&g, self.line, i))
            .collect();
        if *self.shared.centres.borrow() != centres {
            *self.shared.centres.borrow_mut() = centres;
            let view = window.current_view();
            cx.notify(view);
        }
        // The focused day's card, unless the pointer's is showing.
        let mut children = Vec::new();
        if let (Some(i), Some(card), None) = (self.focused, &self.card, self.shared.hovered.get()) {
            let centre = Self::centre(&g, self.line, i);
            let mut el = card
                .tooltip(&self.data, &self.palette, centre, bounds.size)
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
        if g.stacked {
            self.paint_stack(&g, &bounds, window);
        }
        // The chosen line's area, split at missing quotes: one continuous area would imply
        // prices across a gap in the source.
        if g.stacked {
        } else if let Some((_, ys)) = g.ys.iter().find(|(l, _)| *l == self.line) {
            let samples: Vec<_> =
                g.xs.iter()
                    .zip(ys)
                    .map(|(x, y)| y.map(|y| (*x, y)))
                    .collect();
            for run in samples.split(Option::is_none).filter(|run| run.len() > 1) {
                let pts: Vec<_> = run.iter().flatten().copied().collect();
                Area::new()
                    .data(pts)
                    .x(|p| Some(p.0))
                    .y0(f.bottom())
                    .y1(|p| Some(p.1))
                    .fill(p.accent.opacity(0.13))
                    .curve(Curve::Linear)
                    .paint(&bounds, window);
            }
        }
        for (index, ys) in g.ys.iter().filter(|_| !g.stacked) {
            let line = &self.data.lines[*index];
            let mut path = PathBuilder::stroke(px(if *index == self.line { 2.4 } else { 1.6 }));
            if line.dashed() {
                path = path.dash_array(&[px(5.), px(4.)]);
            }
            let mut join = false;
            for (x, y) in g.xs.iter().zip(ys) {
                let Some(y) = y else {
                    join = false;
                    continue;
                };
                let at = bounds.origin + point(px(*x), px(*y));
                if join {
                    path.line_to(at);
                } else {
                    path.move_to(at);
                }
                join = true;
            }
            if let Ok(stroke) = path.build() {
                window.paint_path(stroke, line.colour(&p))
            }
        }
        // The value axis' labels, over the lines.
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
        // The last day's value, ringed on the chosen line while no card shows.
        if !g.stacked && self.focused.is_none() && self.shared.hovered.get().is_none() {
            let last = g.xs.len() - 1;
            let c = Self::centre(&g, self.line, last);
            window.paint_quad(ring(bounds.origin + c, 8., p.accent, p.surface, 1.5));
        }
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
        let c = Self::centre(g, self.line, i);
        Some(TooltipState::new(i, c, vec![]))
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
        let i = state.index;
        let card = DayCard {
            title: words::day(&self.data.days[i]),
            rows: self
                .data
                .visible(self.line)
                .into_iter()
                .map(|l| {
                    let line = &self.data.lines[l];
                    (l, line.label.clone(), line.readout(i, &self.currency))
                })
                .collect(),
        };
        Some(
            card.tooltip(&self.data, &self.palette, cursor, bounds.size)
                .cross_line(CrossLine::new(state.cross_line))
                .dots(self.dots(g, i))
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn allocation_uses_server_geometry_and_omits_invalid_shares() {
        assert_eq!(
            bar_width(&json!({"bar_share":"25.0","share":"31.7"})),
            Some(0.25)
        );
        for value in [json!(null), json!("0"), json!("-2"), json!("100.1")] {
            assert_eq!(bar_width(&json!({"bar_share":value})), None);
        }
    }
    #[test]
    fn portfolio_gaps_stay_missing_and_values_are_exact() {
        let d = json!({"series":[{"date":"2026-01-01","value":"100.0100","price":null},{"date":"2026-02-01","value":"200","price":"12.34"}]});
        let s = Samples::parse(&d).unwrap();
        assert_eq!(s.lines[0].values[0].as_ref().unwrap().as_str(), "100.0100");
        assert_eq!(s.lines[1].values[0], None);
    }

    #[test]
    fn compares_growth_against_matching_benchmark_units_only() {
        let data = json!({"benchmarks":[{"symbol":"TEST"}],"series":[
          {"date":"2026-01-01","value":"12.25","growth":"0.081234","benchmarks":[["10","-0.02"]]},
          {"date":"2026-01-02","value":"11.00","growth":null,"benchmarks":[[null,"0.05"]]}
        ]});
        let parsed = Samples::parse(&data).unwrap();
        assert_eq!(parsed.visible(0), [0, 2]);
        assert_eq!(parsed.visible(1), [1, 3]);
        // A return reads with two decimals (DESIGN.md §17.4).
        assert_eq!(parsed.lines[1].readout(0, "USD"), "8.12%");
        assert_eq!(parsed.lines[1].readout(1, "USD"), "Unavailable");
        assert_eq!(parsed.lines[3].label, "TEST growth");
        assert_eq!(parsed.lines[3].readout(0, "USD"), "-2.00%");
    }

    #[test]
    fn the_money_added_line_is_dashed_and_classes_are_named() {
        let d = json!({"series":[{"date":"2026-01-01","value":"100","put_in":"90"},{"date":"2026-02-01","value":"120","put_in":"95"}]});
        let s = Samples::parse(&d).unwrap();
        assert_eq!(s.lines[1].label, "Starting value plus money added");
        assert!(s.lines[1].dashed() && !s.lines[0].dashed());
        // The mix over time: one stacked band per class, in the web's class order; the day card
        // says each class's value and share.
        let d = json!({"points":[
            {"date":"2026-01-01","total":"100","classes":{"bonds":{"value":"40","share":"40.0","bar_share":"40.0"},"us_stocks":{"value":"60","share":"60.0","bar_share":"60.0"}}},
            {"date":"2026-02-01","total":"110","classes":{"bonds":{"value":"42.35","share":"38.5","bar_share":"38.5"},"us_stocks":{"value":"67.65","share":"61.5","bar_share":"61.5"}}}]});
        let s = Samples::parse(&d).unwrap();
        assert!(s.stacked);
        assert_eq!(s.lines[0].label, "US stocks");
        assert_eq!(s.lines[1].label, "Bonds");
        assert_eq!(s.lines[0].readout(1, "USD"), "$67.65 · 61.5%");
        assert_eq!(s.visible(0), [0, 1]);
    }

    #[test]
    fn a_read_with_one_day_says_why() {
        let one = json!({"series":[{"date":"2026-01-01","value":"100"}]});
        let plot = InvestmentPlot::new(&one, "USD".into(), false).unwrap();
        assert_eq!(plot.empty(), Some("No value in this period."));
        let plot = InvestmentPlot::new(&one, "USD".into(), true).unwrap();
        assert_eq!(plot.empty(), Some("No growth line for this period."));
        let mix = json!({"points":[]});
        assert_eq!(
            InvestmentPlot::new(&mix, "USD".into(), false)
                .unwrap()
                .empty(),
            Some("No mix for this period.")
        );
        assert!(InvestmentPlot::new(&json!({"holdings": []}), "USD".into(), false).is_none());
    }
}
