//! The drawing: two plots on `gpui-component`'s plot layer, one for dated lines (Balance, Net
//! worth) and one for category bars (Spending, Budget). Scales, axis labels, bars, the hover
//! tracking and the hover card are the plot layer's; the dashed forecast, the estimate band and
//! the below-zero colouring are drawn with GPUI paths here, where the layer falls short
//! (DESIGN.md §9). Colours come from the desktop's theme tokens only.

use super::axis::{self, AxisLine};
use super::geometry::{self, Frame, XScale, YScale};
use super::model::{Card, Chart, Swatch, Tone};
use super::read::Money;
use crate::appearance::hsla;
use crate::report;
use crate::theme::Tokens;
use gpui::{
    AnyElement, App, Bounds, ContentMask, ElementId, Hsla, IntoElement, PathBuilder, Pixels, Point,
    TextAlign, Window, fill, point, px, size,
};
use gpui_component::plot::label::{PlotLabel, Text, measure_text_width, truncate_text_to_width};
use gpui_component::plot::tooltip::{CrossLine, Dot, Tooltip};
use gpui_component::plot::{
    AxisText, Curve, Grid, Plot, PlotAxis, PlotElement, PlotHover, TooltipState, shape::Area,
};
use rust_decimal::Decimal;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// The chart colours, from the theme tokens (DESIGN.md §9: history in the accent colour,
/// minimum balance or credit limit in the warning colour, negative values red).
#[derive(Clone, Copy, Debug)]
pub struct Palette {
    pub accent: Hsla,
    pub warning: Hsla,
    pub negative: Hsla,
    pub positive: Hsla,
    pub text: Hsla,
    pub secondary: Hsla,
    pub border: Hsla,
    pub surface: Hsla,
    /// The chart card's own colour, behind the axis labels.
    pub raised: Hsla,
}

impl Palette {
    pub fn new(t: &Tokens) -> Self {
        Palette {
            accent: hsla(t.accent),
            warning: hsla(t.warning),
            negative: hsla(t.negative),
            positive: hsla(t.positive),
            text: hsla(t.text),
            secondary: hsla(t.text_secondary),
            border: hsla(t.border),
            surface: hsla(t.surface),
            raised: hsla(t.raised),
        }
    }

    /// One fixed colour per asset class (web: `lib/labels.ts`, decision 348), so a class keeps
    /// its colour on every chart and legend. Taken from the theme: US stocks in the accent,
    /// the other classes the accent's hue turned by a fixed share of the circle each (at the
    /// accent's lightness, never greyer than a chart can tell apart), cash in the secondary
    /// text colour and Unclassified in the border colour, as the web's greys.
    pub fn asset_class(&self, class: &str) -> Hsla {
        let turn = match class {
            "us_stocks" => 0,
            "international_stocks" => 1,
            "bonds" => 2,
            "real_estate" => 3,
            "commodities" => 4,
            "crypto" => 5,
            "cash" => return self.secondary,
            "unclassified" => return self.border,
            _ => 6,
        };
        let a = self.accent;
        Hsla {
            h: (a.h + turn as f32 / 7.).fract(),
            s: a.s.max(0.45),
            l: a.l.clamp(0.35, 0.65),
            a: 1.,
        }
    }

    pub fn swatch(&self, s: Swatch) -> Hsla {
        match s {
            Swatch::History | Swatch::Forecast => self.accent,
            Swatch::Band => self.accent.opacity(0.35),
            Swatch::Budget => self.border,
            Swatch::Reference => self.warning,
            Swatch::PutIn => self.secondary,
        }
    }

    pub fn tone(&self, t: Tone) -> Option<Hsla> {
        match t {
            Tone::Plain => None,
            Tone::Positive => Some(self.positive),
            Tone::Negative => Some(self.negative),
            Tone::Warning => Some(self.warning),
        }
    }
}

/// The hover card, one layout for every chart and for pointer and keyboard alike.
pub fn card_tooltip(
    card: &Card,
    palette: &Palette,
    cursor: Point<Pixels>,
    within: gpui::Size<Pixels>,
) -> Tooltip {
    let mut t = Tooltip::new(cursor, within)
        .gap(px(12.))
        .title(card.title.clone());
    for r in &card.rows {
        t = match r.swatch {
            Some(s) => t.row(palette.swatch(s), r.label.clone(), r.value.clone()),
            None => t.plain_row(r.label.clone(), r.value.clone()),
        };
        if let Some(c) = palette.tone(r.tone) {
            t = t.value_color(c);
        }
        // A scheduled transaction's description, on its own line under the payee (#36).
        if let Some(d) = &r.detail {
            t = t.plain_row(format!("  {d}"), "");
        }
    }
    if let Some(f) = &card.foot {
        t = t.plain_row(f.clone(), "");
    }
    t
}

/// Where each item was drawn, shared with the view (the screen reader's point node, clicks).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Layout {
    /// Per item: the centre the hover card points at, relative to the plot.
    pub centres: Vec<Point<Pixels>>,
    /// Bars: each band's top and height. Lines: empty.
    pub bands: Vec<(f32, f32)>,
}

/// What the view and the plot share across frames.
#[derive(Clone, Default)]
pub struct Shared {
    /// The item under the pointer, written every frame by the plot.
    pub hovered: Rc<Cell<Option<usize>>>,
    pub layout: Rc<RefCell<Layout>>,
    /// The plot's bounds in the window, written every frame by the plot (a click's position
    /// becomes a day with it, #36).
    pub bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
}

const PAD_TOP: f32 = 22.;
const PAD_BOTTOM: f32 = 24.;
const PAD_X: f32 = 10.;
const LABEL_SIZE: f32 = 11.;

/// The row of scheduled days under the date axis (#36, purser 379): its height (the plot grows
/// by it, so the lines keep theirs), how far below the plot's baseline it starts (under the
/// axis labels), and each day's mark (a 7 px dot, 10 px when it is the active day). Its target
/// is the pointer's snap, [`geometry::SNAP_PX`] each side: 24 px wide.
pub const ROW_H: f32 = 18.;
const ROW_TOP: f32 = 22.;
const ROW_DOT: f32 = 7.;
const ROW_DOT_ACTIVE: f32 = 10.;
/// The active point: 8 px, grown to 12 px on a chart that marks scheduled days.
const ACTIVE_DOT: f32 = 8.;
const ACTIVE_DOT_SCHEDULED: f32 = 12.;

/// A round mark: a filled circle with an outline.
pub(super) fn ring(
    centre: Point<Pixels>,
    diameter: f32,
    fill_colour: Hsla,
    stroke: Hsla,
    width: f32,
) -> gpui::PaintQuad {
    gpui::quad(
        Bounds::new(
            centre - point(px(diameter / 2.), px(diameter / 2.)),
            size(px(diameter), px(diameter)),
        ),
        px(diameter / 2.),
        fill_colour,
        px(width),
        stroke,
        gpui::BorderStyle::Solid,
    )
}

fn dec(m: &Money) -> Decimal {
    m.decimal()
}

/// Publish this frame's layout; when it moved, redraw the view so its point node follows.
fn publish(shared: &Shared, layout: Layout, window: &mut Window, cx: &mut App) {
    let changed = *shared.layout.borrow() != layout;
    if changed {
        *shared.layout.borrow_mut() = layout;
        let view = window.current_view();
        cx.notify(view);
    }
}

/// The keyboard's card for the focused item, prepainted as the plot's child (the pointer's
/// card wins while the pointer is over the plot).
/// A pinned card (#36) is drawn the same way, whether the plot has the focus or not, without the
/// dashed guide: the plot paints a solid one for it.
#[allow(clippy::too_many_arguments)]
fn keyboard_card(
    chart: &Chart,
    focused: Option<usize>,
    pinned: bool,
    shared: &Shared,
    palette: &Palette,
    bands: bool,
    guide: Option<(f32, f32)>,
    bounds: Bounds<Pixels>,
    window: &mut Window,
    cx: &mut App,
) -> Vec<AnyElement> {
    let Some(item) = focused else { return vec![] };
    if shared.hovered.get().is_some() {
        return vec![];
    }
    let Some(card) = chart.card(item) else {
        return vec![];
    };
    let layout = shared.layout.borrow();
    let Some(&centre) = layout.centres.get(item) else {
        return vec![];
    };
    let mut tip = card_tooltip(&card, palette, centre, bounds.size)
        .glide(false)
        .progress(1.0);
    tip = if bands {
        let thickness = layout.bands.get(item).map(|b| b.1).unwrap_or(16.);
        tip.cross_line(CrossLine::new(centre).horizontal().band(px(thickness)))
    } else {
        let dot = if chart.marks_scheduled() {
            ACTIVE_DOT_SCHEDULED
        } else {
            ACTIVE_DOT
        };
        let tip = tip.dots([Dot::new(centre)
            .size(px(dot))
            .fill(palette.accent)
            .stroke(palette.surface)]);
        if pinned {
            tip
        } else {
            tip.cross_line(guide_line(centre, guide))
        }
    };
    let mut el = tip.into_any_element();
    el.prepaint_as_root(bounds.origin, bounds.size.into(), window, cx);
    vec![el]
}

/// The guide line at `centre`: the plot's whole height, or from `guide`'s top through the row
/// of scheduled days (#36).
fn guide_line(centre: Point<Pixels>, guide: Option<(f32, f32)>) -> CrossLine {
    match guide {
        Some((top, length)) => CrossLine::new(centre).span(top, length),
        None => CrossLine::new(centre),
    }
}

// ---------------------------------------------------------------------------------------------
// Dated lines: Balance and Net worth
// ---------------------------------------------------------------------------------------------

/// Every value a dated chart plots, as the read sent it: its points, the estimate band's
/// edges, the minimum balance and credit limit, and a brokerage account's "Starting value plus
/// money added". The plot's scale spans them, and the value axis labels their high and low.
pub fn line_values(chart: &Chart) -> Vec<&Money> {
    match chart {
        Chart::Balance(b) => b
            .points
            .iter()
            .flat_map(|p| {
                [
                    Some(&p.value),
                    p.low.as_ref(),
                    p.high.as_ref(),
                    p.put_in.as_ref(),
                ]
                .into_iter()
                .flatten()
            })
            .chain(b.minimum_balance())
            .chain(b.credit_limit.as_ref())
            .collect(),
        Chart::NetWorth(n) => n.points.iter().map(|p| &p.value).collect(),
        _ => Vec::new(),
    }
}

/// A dated chart's value axis for values `lo` to `hi` drawn `pixels` apart, in the read's
/// currency ("$18.7k").
pub fn line_axis(chart: &Chart, lo: Decimal, hi: Decimal, pixels: f32) -> Vec<AxisLine> {
    let currency = match chart {
        Chart::Balance(b) => b.currency.as_str(),
        _ => "USD",
    };
    axis::lines(lo, hi, pixels, |v| super::words::compact(v, currency))
}

/// Balance (history, dashed forecast, band, reference lines, Today, the extreme, scheduled
/// days) or Net worth (history with its area), on one plot.
pub struct LinePlot {
    pub id: ElementId,
    pub chart: Rc<Chart>,
    pub palette: Palette,
    /// The keyboard's item, when the plot has focus, or the pinned day (#36).
    pub focused: Option<usize>,
    /// The focused item's card is pinned (#36): the pointer does not move it.
    pub pinned: bool,
    pub shared: Shared,
    geo: Option<LineGeo>,
}

struct LineGeo {
    frame: Frame,
    xs: Vec<f32>,
    ys: Vec<f32>,
    /// The value scale, for the value axis.
    y: YScale,
    /// The value axis: the read's high and low, and one round step between.
    axis: Vec<AxisLine>,
    /// A brokerage account's "Starting value plus money added" per point (#1344).
    put_in: Vec<Option<f32>>,
    /// Per item: the band's (low, high) y.
    band: Vec<Option<(f32, f32)>>,
    /// Reference lines: y, label.
    refs: Vec<(f32, String)>,
    zero: Option<f32>,
    negative: bool,
    ticks: Vec<(f32, String)>,
    /// The scheduled days (#36): the pointer snaps to them and the row marks them.
    scheduled: Vec<usize>,
    /// The row of scheduled days' top, when the chart has any.
    row: Option<f32>,
}

impl LineGeo {
    /// The guide line's span (#36): from above the plot through the row of scheduled days.
    fn guide(&self) -> Option<(f32, f32)> {
        let top = PAD_TOP - 8.;
        self.row.map(|row| (top, row + ROW_H - 2. - top))
    }
}

impl LinePlot {
    pub fn new(
        id: impl Into<ElementId>,
        chart: Rc<Chart>,
        palette: Palette,
        focused: Option<usize>,
        shared: Shared,
    ) -> Self {
        LinePlot {
            id: id.into(),
            chart,
            palette,
            focused,
            pinned: false,
            shared,
            geo: None,
        }
    }

    /// Keep the focused item's card open whatever the pointer does (#36).
    pub fn pinned(mut self, pinned: bool) -> Self {
        self.pinned = pinned;
        self
    }

    /// How much taller than its lines the plot is: the row of scheduled days, when the chart
    /// has any (#36).
    pub fn extra_height(chart: &Chart) -> f32 {
        if chart.scheduled_days().is_empty() {
            0.
        } else {
            ROW_H
        }
    }

    fn geometry(&self, bounds: &Bounds<Pixels>) -> LineGeo {
        let w = bounds.size.width.as_f32();
        let h = bounds.size.height.as_f32();
        let scheduled = self.chart.scheduled_days();
        let row_h = Self::extra_height(&self.chart);
        let frame = Frame {
            left: PAD_X,
            top: PAD_TOP,
            width: (w - 2. * PAD_X).max(1.),
            height: (h - PAD_TOP - PAD_BOTTOM - row_h).max(1.),
        };
        // (day, value, band) per point, and the reference lines, all as the read sent them.
        let (days, values, bands, refs, owed): (
            Vec<_>,
            Vec<_>,
            Vec<_>,
            Vec<(Decimal, String)>,
            bool,
        ) = match &*self.chart {
            Chart::Balance(b) => {
                let mut refs = Vec::new();
                if let Some(m) = b.minimum_balance() {
                    refs.push((dec(m), format!("Minimum {}", m.display())));
                }
                if let Some(l) = &b.credit_limit {
                    refs.push((dec(l), format!("Credit limit {}", l.display())));
                }
                (
                    b.points.iter().map(|p| p.date.ordinal()).collect(),
                    b.points.iter().map(|p| dec(&p.value)).collect(),
                    b.points
                        .iter()
                        .map(|p| match (&p.low, &p.high) {
                            (Some(l), Some(h)) => Some((dec(l), dec(h))),
                            _ => None,
                        })
                        .collect(),
                    refs,
                    b.owed,
                )
            }
            Chart::NetWorth(n) => (
                n.points.iter().map(|p| p.date.ordinal()).collect(),
                n.points.iter().map(|p| dec(&p.value)).collect(),
                vec![None; n.points.len()],
                Vec::new(),
                false,
            ),
            _ => Default::default(),
        };
        let put_in: Vec<Option<Decimal>> = match &*self.chart {
            Chart::Balance(b) if b.has_put_in() => b
                .points
                .iter()
                .map(|p| p.put_in.as_ref().map(dec))
                .collect(),
            _ => Vec::new(),
        };
        let (y, lo, hi) = YScale::padded(line_values(&self.chart).into_iter().map(dec), frame);
        let axis = line_axis(&self.chart, lo, hi, y.y(lo) - y.y(hi));
        let x = XScale::new(days.iter().copied(), frame);
        let negative = !owed
            && match &*self.chart {
                Chart::Balance(b) => b.points.iter().any(|p| p.value.is_negative()),
                Chart::NetWorth(n) => n.points.iter().any(|p| p.value.is_negative()),
                _ => false,
            };
        let (first, last) = match &*self.chart {
            Chart::Balance(b) => (
                b.points.first().map(|p| &p.date),
                b.points.last().map(|p| &p.date),
            ),
            Chart::NetWorth(n) => (
                n.points.first().map(|p| &p.date),
                n.points.last().map(|p| &p.date),
            ),
            _ => (None, None),
        };
        let ticks = first
            .zip(last)
            .map(|(f, l)| {
                geometry::month_ticks(f, l, frame.width)
                    .into_iter()
                    .map(|t| (x.x(t.day), t.label))
                    .collect()
            })
            .unwrap_or_default();
        let row = (!scheduled.is_empty()).then(|| frame.bottom() + ROW_TOP);
        LineGeo {
            scheduled,
            row,
            frame,
            xs: days.iter().map(|d| x.x(*d)).collect(),
            ys: values.iter().map(|v| y.y(*v)).collect(),
            band: bands
                .iter()
                .map(|b| b.map(|(l, h)| (y.y(l), y.y(h))))
                .collect(),
            refs: refs.into_iter().map(|(v, l)| (y.y(v), l)).collect(),
            zero: negative.then(|| y.y(Decimal::ZERO)),
            negative,
            ticks,
            put_in: put_in.iter().map(|v| v.map(|v| y.y(v))).collect(),
            axis,
            y,
        }
    }

    /// The line through `ix`, solid or dashed, stepped or straight.
    fn stroke(
        &self,
        g: &LineGeo,
        ix: &[usize],
        origin: Point<Pixels>,
        dashed: bool,
        stepped: bool,
    ) -> Option<gpui::Path> {
        if ix.len() < 2 {
            return None;
        }
        let at = |i: usize| origin + point(px(g.xs[i]), px(g.ys[i]));
        let mut b = PathBuilder::stroke(px(2.));
        if dashed {
            b = b.dash_array(&[px(5.), px(4.)]);
        }
        b.move_to(at(ix[0]));
        for w in ix.windows(2) {
            if stepped {
                b.line_to(origin + point(px(g.xs[w[1]]), px(g.ys[w[0]])));
            }
            b.line_to(at(w[1]));
        }
        b.build().ok()
    }

    fn paint_series(
        &self,
        g: &LineGeo,
        bounds: &Bounds<Pixels>,
        colour: Hsla,
        window: &mut Window,
    ) {
        let origin = bounds.origin;
        match &*self.chart {
            Chart::Balance(b) => {
                let history: Vec<usize> = (0..b.points.len())
                    .filter(|&i| !b.points[i].forecast)
                    .collect();
                // The forecast is joined at Today's balance, then steps day by day.
                let mut forecast: Vec<usize> = history.last().copied().into_iter().collect();
                forecast.extend((0..b.points.len()).filter(|&i| b.points[i].forecast));
                if let Some(p) = self.stroke(g, &history, origin, false, false) {
                    window.paint_path(p, colour);
                }
                if let Some(p) = self.stroke(g, &forecast, origin, true, true) {
                    window.paint_path(p, colour);
                }
            }
            Chart::NetWorth(_) => {
                let all: Vec<usize> = (0..g.xs.len()).collect();
                if let Some(p) = self.stroke(g, &all, origin, false, false) {
                    window.paint_path(p, colour);
                }
            }
            _ => {}
        }
    }
}

impl IntoElement for LinePlot {
    type Element = PlotElement<Self>;
    fn into_element(self) -> Self::Element {
        PlotElement::new(self)
    }
}

impl Plot for LinePlot {
    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn prepaint(
        &mut self,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<AnyElement> {
        let g = self.geometry(&bounds);
        let layout = Layout {
            centres: g
                .xs
                .iter()
                .zip(&g.ys)
                .map(|(x, y)| point(px(*x), px(*y)))
                .collect(),
            bands: Vec::new(),
        };
        publish(&self.shared, layout, window, cx);
        self.shared.bounds.set(Some(bounds));
        let guide = g.guide();
        self.geo = Some(g);
        keyboard_card(
            &self.chart,
            self.focused,
            self.pinned,
            &self.shared,
            &self.palette,
            false,
            guide,
            bounds,
            window,
            cx,
        )
    }

    fn paint(&mut self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
        let Some(g) = self.geo.take() else { return };
        let p = self.palette;
        let origin = bounds.origin;
        let f = g.frame;

        // The value axis' lines, behind everything (X16); its labels go over the marks.
        axis::paint_grid(&g.axis, |v| g.y.y(v), &p, &bounds, window);
        // The estimate band (forecast days with a range), stepped like the forecast.
        let banded: Vec<usize> = (0..g.band.len()).filter(|&i| g.band[i].is_some()).collect();
        if banded.len() >= 2 {
            let mut b = PathBuilder::fill();
            let first = banded[0];
            b.move_to(origin + point(px(g.xs[first]), px(g.band[first].unwrap().1)));
            for w in banded.windows(2) {
                let hi = g.band[w[0]].unwrap().1;
                b.line_to(origin + point(px(g.xs[w[1]]), px(hi)));
                b.line_to(origin + point(px(g.xs[w[1]]), px(g.band[w[1]].unwrap().1)));
            }
            for w in banded.windows(2).rev() {
                let lo = g.band[w[1]].unwrap().0;
                b.line_to(origin + point(px(g.xs[w[1]]), px(lo)));
                b.line_to(origin + point(px(g.xs[w[1]]), px(g.band[w[0]].unwrap().0)));
            }
            b.close();
            if let Ok(path) = b.build() {
                window.paint_path(path, p.accent.opacity(0.16));
            }
        }

        // Net worth's area under its line.
        if let Chart::NetWorth(_) = &*self.chart {
            let pts: Vec<(f32, f32)> = g.xs.iter().copied().zip(g.ys.iter().copied()).collect();
            Area::new()
                .data(pts)
                .x(|p| Some(p.0))
                .y0(f.bottom())
                .y1(|p| Some(p.1))
                .fill(p.accent.opacity(0.12))
                .curve(Curve::Linear)
                .paint(&bounds, window);
        }

        // Zero, when the plot goes below it.
        if let Some(z) = g.zero {
            Grid::new()
                .y([px(z)])
                .stroke(p.border)
                .paint(&bounds, window);
        }

        // Reference lines: minimum balance, credit limit; labelled at the left, over the
        // history, so the forecast's extreme keeps its own label clear.
        for (y, label) in &g.refs {
            Grid::new()
                .y([px(*y)])
                .stroke(p.warning)
                .dash_array(&[px(6.), px(4.)])
                .paint(&bounds, window);
            PlotLabel::new(vec![
                Text::new(
                    label.clone(),
                    point(px(f.left + 2.), px(y - LABEL_SIZE - 3.)),
                    p.warning,
                )
                .font_size(px(LABEL_SIZE))
                .align(TextAlign::Left),
            ])
            .paint(&bounds, window, cx);
        }

        // Today: where history ends and the forecast begins.
        if let Chart::Balance(b) = &*self.chart
            && let Some(i) = b.today_index()
            && let Some(&x) = g.xs.get(i)
        {
            Grid::new()
                .x([px(x)])
                .stroke(p.secondary.opacity(0.6))
                .dash_array(&[px(2.), px(3.)])
                .paint(&bounds, window);
            PlotLabel::new(vec![
                Text::new("Today", point(px(x + 4.), px(4.)), p.secondary)
                    .font_size(px(LABEL_SIZE)),
            ])
            .paint(&bounds, window, cx);
        }

        // A brokerage account's "Starting value plus money added": dashed, in the secondary
        // colour, under the value's line (#1344); a day without it breaks the line.
        let mut path = PathBuilder::stroke(px(1.5)).dash_array(&[px(5.), px(4.)]);
        let mut drawn = false;
        let mut join = false;
        for (x, y) in g.xs.iter().zip(&g.put_in) {
            match y {
                Some(y) => {
                    let at = origin + point(px(*x), px(*y));
                    if join {
                        path.line_to(at);
                        drawn = true;
                    } else {
                        path.move_to(at);
                    }
                    join = true;
                }
                None => join = false,
            }
        }
        if drawn && let Ok(path) = path.build() {
            window.paint_path(path, p.secondary);
        }

        // The lines: history in the accent colour, the forecast dashed; red below zero.
        self.paint_series(&g, &bounds, p.accent, window);
        if g.negative
            && let Some(z) = g.zero
        {
            let below = Bounds::new(
                origin + point(px(0.), px(z)),
                size(bounds.size.width, (bounds.size.height - px(z)).max(px(0.))),
            );
            window.with_content_mask(Some(ContentMask { bounds: below }), |window| {
                self.paint_series(&g, &bounds, p.negative, window);
            });
        }

        // A pinned day's guide line: solid, from above the plot through the row (#36).
        if self.pinned
            && let Some(&x) = self.focused.and_then(|i| g.xs.get(i))
        {
            let (top, length) = g.guide().unwrap_or((0., bounds.size.height.as_f32()));
            window.paint_quad(fill(
                Bounds::new(
                    origin + point(px(x - 0.5), px(top)),
                    size(px(1.), px(length)),
                ),
                p.secondary.opacity(0.9),
            ));
        }

        if let Chart::Balance(b) = &*self.chart {
            // The extreme (lowest, or most owed): a dot and its label.
            if let Some(m) = b.extreme()
                && let (Some(i), Some(v)) = (m.index, &m.value)
                && let (Some(&x), Some(&y)) = (g.xs.get(i), g.ys.get(i))
            {
                let colour = if v.is_negative() && !b.owed {
                    p.negative
                } else {
                    p.text
                };
                let dot = 7.;
                window.paint_quad(
                    fill(
                        Bounds::new(
                            origin + point(px(x - dot / 2.), px(y - dot / 2.)),
                            size(px(dot), px(dot)),
                        ),
                        colour,
                    )
                    .corner_radii(px(dot / 2.)),
                );
                let label = format!("{} {}", super::words::extreme(b.owed), v.display());
                // Beside the dot, never on it: above it (below it in the plot's top half), on the
                // side with more room.
                let below = y < f.top + f.height / 2.;
                let ly = if below { y + 5. } else { y - LABEL_SIZE - 6. };
                let (lx, align) = if x > f.left + f.width / 2. {
                    (x - 6., TextAlign::Right)
                } else {
                    (x + 6., TextAlign::Left)
                };
                PlotLabel::new(vec![
                    Text::new(label, point(px(lx), px(ly)), colour)
                        .font_size(px(LABEL_SIZE))
                        .align(align),
                ])
                .paint(&bounds, window, cx);
            }
        }

        // The gain at the right edge (#1344): a bracket from the value's last day to the
        // "Starting value plus money added" line, labelled as the web's ("+$3,629 gain").
        if let Some((label, tone)) = self.chart.gain_label()
            && let (Some(&x), Some(&y0), Some(Some(y1))) =
                (g.xs.last(), g.ys.last(), g.put_in.last())
        {
            let (top, bottom) = (y0.min(*y1), y0.max(*y1));
            let colour = p.tone(tone).unwrap_or(p.text);
            let mut bracket = PathBuilder::stroke(px(1.25));
            bracket.move_to(origin + point(px(x - 4.), px(top)));
            bracket.line_to(origin + point(px(x), px(top)));
            bracket.line_to(origin + point(px(x), px(bottom)));
            bracket.line_to(origin + point(px(x - 4.), px(bottom)));
            if let Ok(path) = bracket.build() {
                window.paint_path(path, colour);
            }
            PlotLabel::new(vec![
                Text::new(
                    label,
                    point(px(x - 8.), px((top + bottom) / 2. - 7.)),
                    colour,
                )
                .font_size(px(LABEL_SIZE))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .align(TextAlign::Right),
            ])
            .paint(&bounds, window, cx);
        }

        // The value axis' labels, over the lines: clear of the reference lines' labels and of
        // the extreme's label when that sits at the left.
        let mut avoid: Vec<f32> = g.refs.iter().map(|r| r.0).collect();
        if let Chart::Balance(b) = &*self.chart
            && let Some(i) = b.extreme().and_then(|m| m.index)
            && let (Some(&x), Some(&y)) = (g.xs.get(i), g.ys.get(i))
            && x < f.left + 200.
        {
            // The extreme's label is above its dot in the plot's lower half, below it above.
            let below = y < f.top + f.height / 2.;
            let label_top = if below { y + 5. } else { y - LABEL_SIZE - 6. };
            avoid.push(label_top + LABEL_SIZE + 4.);
        }
        axis::paint_labels(
            &g.axis,
            |v| g.y.y(v),
            f.left + 2.,
            &avoid,
            &p,
            p.raised,
            &bounds,
            window,
            cx,
        );

        // The date axis.
        PlotAxis::new()
            .x(px(f.bottom()))
            .x_label(g.ticks.iter().map(|(x, label)| {
                AxisText::new(label.clone(), px(*x), p.secondary).align(TextAlign::Center)
            }))
            .stroke(p.border)
            .paint(&bounds, window, cx);

        // The row of scheduled days under the axis (#36): a mark per day, the active one
        // (under the pointer, or the focused or pinned day) grown and filled.
        if let Some(row) = g.row {
            let active = self.shared.hovered.get().or(self.focused);
            let cy = row + (ROW_H - 2.) / 2.;
            for &i in &g.scheduled {
                let Some(&x) = g.xs.get(i) else { continue };
                let on = active == Some(i);
                window.paint_quad(ring(
                    origin + point(px(x), px(cy)),
                    if on { ROW_DOT_ACTIVE } else { ROW_DOT },
                    if on { p.accent } else { p.surface },
                    p.accent,
                    1.5,
                ));
            }
        }
        self.geo = Some(g);
    }

    fn tooltip_state(
        &self,
        position: Point<Pixels>,
        _bounds: Bounds<Pixels>,
        _cx: &App,
    ) -> Option<TooltipState> {
        // A pinned card stays where it is; the pointer moves nothing (#36).
        if self.pinned {
            return None;
        }
        let g = self.geo.as_ref()?;
        // A scheduled day within 12 px wins (#36); anywhere else the nearest day.
        let i = geometry::snap(&g.xs, position.x.as_f32(), &g.scheduled)?;
        let c = point(px(g.xs[i]), px(g.ys[i]));
        Some(TooltipState::new(i, c, vec![c]))
    }

    fn hover(&mut self, hover: Option<&PlotHover>, _window: &mut Window, cx: &mut App) {
        let now = hover.filter(|h| h.is_hovered()).map(|h| h.state().index);
        if self.shared.hovered.replace(now) != now
            && let Some(i) = now
        {
            // The suite's snapping check reads which day the pointer reads.
            report::event(
                cx,
                "chart_hover",
                serde_json::json!({
                    "chart": self.chart.kind(),
                    "item": i,
                    "scheduled": self.chart.scheduled_days().contains(&i),
                }),
            );
        }
    }

    fn tooltip(
        &self,
        state: &TooltipState,
        cursor: Point<Pixels>,
        bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Option<AnyElement> {
        let card = self.chart.card(state.index)?;
        let p = self.palette;
        let (dot, guide) = match &self.geo {
            Some(g) if self.chart.marks_scheduled() => (ACTIVE_DOT_SCHEDULED, g.guide()),
            _ => (ACTIVE_DOT, None),
        };
        Some(
            card_tooltip(&card, &p, cursor, bounds.size)
                .cross_line(guide_line(state.cross_line, guide))
                .dots(
                    state
                        .dots
                        .iter()
                        .map(|d| Dot::new(*d).size(px(dot)).fill(p.accent).stroke(p.surface)),
                )
                .into_any_element(),
        )
    }
}

// ---------------------------------------------------------------------------------------------
// Category bars: Spending and Budget
// ---------------------------------------------------------------------------------------------

/// One row of the Spending chart, as the read sent it.
struct BarRow {
    name: String,
    /// The amount the bar's length shows.
    value: Money,
    /// "Everything else".
    rest: bool,
}

fn bar_rows(chart: &Chart) -> Vec<BarRow> {
    match chart {
        Chart::Spending(s) => s
            .bars
            .iter()
            .map(|b| BarRow {
                name: b.name.clone(),
                value: b.total.clone(),
                rest: false,
            })
            .chain(s.everything_else.iter().map(|r| BarRow {
                name: "Everything else".into(),
                value: r.total.clone(),
                rest: true,
            }))
            .collect(),
        _ => Vec::new(),
    }
}

/// The height of one Spending bar row.
pub const BAR_ROW: f32 = 30.;

/// The Budget chart's rows, as the web's: a group's heading, then per line its name and
/// "$106 of $75" over its bar.
const BUDGET_HEADING: f32 = 26.;
const BUDGET_ROW: f32 = 44.;
/// The bar's top within its row, and its height.
const BUDGET_BAR_Y: f32 = 20.;
pub const BUDGET_BAR_H: f32 = 12.;

/// One part of a budget bar, from `from` to `to` (shares of the bar's width): the budget's
/// track, a filled part (the actual, what is scheduled to come), or a mark across the bar
/// (where the budget ends, the even pace) `width` pixels wide, standing `overhang` pixels
/// above and below it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BarMark {
    pub from: f32,
    pub to: f32,
    pub colour: Hsla,
    pub kind: MarkKind,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MarkKind {
    Track,
    Fill { rounded: bool },
    Line { width: f32, overhang: f32 },
}

/// A budget bar's parts in drawing order (the web's `BudgetChart`): the track; what is
/// scheduled to come after the actual (the warning colour on a line projected over); the actual
/// (the negative colour over budget); where the budget ends on a bar that runs past it; the
/// even-pace tick in the warning colour (DESIGN.md §9). The Budget chart paints them and
/// [`budget_bar`] lays them out as elements, so a table cell draws the same bar.
pub fn budget_marks(
    shape: &geometry::BudgetShape,
    over: bool,
    projected: bool,
    p: &Palette,
) -> Vec<BarMark> {
    let fill = if over { p.negative } else { p.accent };
    let mut marks = Vec::new();
    if shape.track > 0. {
        marks.push(BarMark {
            from: 0.,
            to: shape.track,
            colour: p.border.opacity(0.6),
            kind: MarkKind::Track,
        });
    }
    if shape.scheduled_end > shape.actual {
        marks.push(BarMark {
            from: shape.actual,
            to: shape.scheduled_end,
            colour: if projected {
                p.warning.opacity(0.55)
            } else {
                fill.opacity(0.35)
            },
            kind: MarkKind::Fill { rounded: false },
        });
    }
    if shape.actual > 0. {
        marks.push(BarMark {
            from: 0.,
            to: shape.actual,
            colour: fill,
            kind: MarkKind::Fill { rounded: true },
        });
    }
    if shape.beyond() {
        marks.push(BarMark {
            from: shape.track,
            to: shape.track,
            colour: p.text,
            kind: MarkKind::Line {
                width: 1.5,
                overhang: 3.,
            },
        });
    }
    if let Some(x) = shape.pace {
        marks.push(BarMark {
            from: x,
            to: x,
            colour: p.warning,
            kind: MarkKind::Line {
                width: 2.,
                overhang: 4.,
            },
        });
    }
    marks
}

/// One budget line's bar as an element, [`BUDGET_BAR_H`] high and as wide as its parent (a
/// table cell): the same parts the Budget chart paints. `shape` comes from
/// [`super::model::budget_shapes`], so bars in one table share a scale.
pub fn budget_bar(
    bar: &super::read::BudgetBar,
    shape: &geometry::BudgetShape,
    cx: &App,
) -> gpui::Div {
    use gpui::{div, prelude::*, relative};
    let p = Palette::new(&crate::appearance::tokens(cx));
    let (over, projected) = super::model::budget_over(bar);
    let mut el = div().relative().w_full().h(px(BUDGET_BAR_H));
    for m in budget_marks(shape, over, projected, &p) {
        el = el.child(match m.kind {
            MarkKind::Line { width, overhang } => div()
                .absolute()
                .left(relative(m.from))
                .ml(px(-width / 2.))
                .top(px(-overhang))
                .w(px(width))
                .h(px(BUDGET_BAR_H + 2. * overhang))
                .bg(m.colour),
            kind => div()
                .absolute()
                .left(relative(m.from))
                .top_0()
                .w(relative((m.to - m.from).max(0.)))
                .h_full()
                .bg(m.colour)
                .when(kind != MarkKind::Fill { rounded: false }, |d| {
                    d.rounded(px(3.))
                })
                .when(kind == MarkKind::Track, |d| {
                    d.border_1().border_color(p.secondary.opacity(0.35))
                }),
        });
    }
    el
}

/// Paint a budget bar's parts into `bar` (its bounds in the window).
fn paint_budget_marks(marks: &[BarMark], bar: Bounds<Pixels>, p: &Palette, window: &mut Window) {
    let w = bar.size.width.as_f32();
    let h = bar.size.height.as_f32();
    for m in marks {
        let x0 = bar.origin.x.as_f32() + m.from * w;
        let x1 = bar.origin.x.as_f32() + m.to * w;
        let top = bar.origin.y.as_f32();
        match m.kind {
            MarkKind::Line { width, overhang } => window.paint_quad(fill(
                Bounds::new(
                    point(px(x0 - width / 2.), px(top - overhang)),
                    size(px(width), px(h + 2. * overhang)),
                ),
                m.colour,
            )),
            kind => {
                let mut q = fill(
                    Bounds::new(point(px(x0), px(top)), size(px((x1 - x0).max(1.)), px(h))),
                    m.colour,
                );
                if kind != (MarkKind::Fill { rounded: false }) {
                    q = q.corner_radii(px(3.));
                }
                if kind == MarkKind::Track {
                    q = q
                        .border_widths(px(1.))
                        .border_color(p.secondary.opacity(0.35));
                }
                window.paint_quad(q);
            }
        }
    }
}

pub struct BarPlot {
    pub id: ElementId,
    pub chart: Rc<Chart>,
    pub palette: Palette,
    pub focused: Option<usize>,
    pub shared: Shared,
    geo: Option<BarGeo>,
}

struct BarGeo {
    /// Per bar: its band's top and height (the hover and the focus highlight).
    bands: Vec<(f32, f32)>,
    /// Per bar: where its card points.
    centres: Vec<Point<Pixels>>,
    kind: BarKind,
}

enum BarKind {
    Spending {
        rows: Vec<BarRow>,
        names: Vec<gpui::SharedString>,
        x: Vec<f32>,
        zero: f32,
        value_x: f32,
    },
    Budget {
        /// Group headings: their y and words.
        headings: Vec<(f32, String)>,
        /// Per bar: its name (shortened to fit), "$106 of $75", whether it is over, its marks,
        /// and its row's top.
        bars: Vec<BudgetRow>,
        width: f32,
    },
}

struct BudgetRow {
    name: gpui::SharedString,
    amounts: String,
    over: bool,
    marks: Vec<BarMark>,
    top: f32,
}

impl BarPlot {
    pub fn new(
        id: impl Into<ElementId>,
        chart: Rc<Chart>,
        palette: Palette,
        focused: Option<usize>,
        shared: Shared,
    ) -> Self {
        BarPlot {
            id: id.into(),
            chart,
            palette,
            focused,
            shared,
            geo: None,
        }
    }

    /// The plot's height for a chart: a row per bar, and on the Budget chart a heading per
    /// group when there are several.
    pub fn height(chart: &Chart) -> f32 {
        match chart {
            Chart::Budget(b) => {
                let shown = b.groups.iter().filter(|g| !g.bars.is_empty()).count();
                let headings = if shown > 1 { shown } else { 0 };
                let bars: usize = b.groups.iter().map(|g| g.bars.len()).sum();
                headings as f32 * BUDGET_HEADING + bars.max(1) as f32 * BUDGET_ROW
            }
            c => bar_rows(c).len().max(1) as f32 * BAR_ROW + 8.,
        }
    }

    fn geometry(&self, bounds: &Bounds<Pixels>, window: &mut Window) -> BarGeo {
        match &*self.chart {
            Chart::Budget(b) => self.budget_geometry(b, bounds, window),
            _ => self.spending_geometry(bounds, window),
        }
    }

    fn budget_geometry(
        &self,
        b: &super::read::BudgetChart,
        bounds: &Bounds<Pixels>,
        window: &mut Window,
    ) -> BarGeo {
        let w = bounds.size.width.as_f32();
        let shapes = super::model::budget_shapes(b);
        let shown = b.groups.iter().filter(|g| !g.bars.is_empty()).count();
        let font = px(12.);
        let (mut headings, mut bars, mut bands, mut centres) =
            (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        let mut y = 0.;
        let mut i = 0;
        for g in b.groups.iter().filter(|g| !g.bars.is_empty()) {
            if shown > 1 {
                headings.push((y + 4., g.label.clone()));
                y += BUDGET_HEADING;
            }
            for bar in &g.bars {
                let shape = shapes[i];
                let (over, projected) = super::model::budget_over(bar);
                let amounts = super::model::budget_amounts(bar);
                let room = w - measure_text_width(&amounts.clone().into(), font, window) - 16.;
                bars.push(BudgetRow {
                    name: truncate_text_to_width(
                        &bar.name.clone().into(),
                        font,
                        room.max(24.),
                        window,
                    ),
                    amounts,
                    over,
                    marks: budget_marks(&shape, over, projected, &self.palette),
                    top: y,
                });
                bands.push((y, BUDGET_ROW - 4.));
                let end = shape.actual.max(shape.scheduled_end) * w;
                centres.push(point(px(end), px(y + BUDGET_BAR_Y + BUDGET_BAR_H / 2.)));
                y += BUDGET_ROW;
                i += 1;
            }
        }
        BarGeo {
            bands,
            centres,
            kind: BarKind::Budget {
                headings,
                bars,
                width: w,
            },
        }
    }

    fn spending_geometry(&self, bounds: &Bounds<Pixels>, window: &mut Window) -> BarGeo {
        let w = bounds.size.width.as_f32();
        let rows = bar_rows(&self.chart);
        let name_w = (w * 0.28).clamp(80., 180.);
        let value_w = 110.;
        let left = name_w + 8.;
        let right = (w - value_w - 8.).max(left + 1.);
        let frame = Frame {
            left,
            top: 4.,
            width: right - left,
            height: 1.,
        };
        // One scale for every bar (decision 335: the bar geometry is the app's).
        let domain = std::iter::once(Decimal::ZERO).chain(rows.iter().map(|r| dec(&r.value)));
        let xs = horizontal(domain, frame);
        let font = px(12.);
        let names = rows
            .iter()
            .map(|r| truncate_text_to_width(&r.name.clone().into(), font, name_w - 8., window))
            .collect();
        let bands: Vec<(f32, f32)> = (0..rows.len())
            .map(|i| (4. + i as f32 * BAR_ROW + 5., BAR_ROW - 10.))
            .collect();
        let zero = xs.y(Decimal::ZERO);
        let x: Vec<f32> = rows.iter().map(|r| xs.y(dec(&r.value))).collect();
        let centres = bands
            .iter()
            .zip(&x)
            .map(|((top, h), x)| point(px(x.max(zero)), px(top + h / 2.)))
            .collect();
        BarGeo {
            bands,
            centres,
            kind: BarKind::Spending {
                names,
                x,
                zero,
                value_x: w - 4.,
                rows,
            },
        }
    }
}

/// A horizontal scale reusing [`YScale`] with the range laid along x.
fn horizontal(domain: impl IntoIterator<Item = Decimal>, frame: Frame) -> YScale {
    // YScale maps the domain onto [bottom, top]; give it a frame whose "bottom" is the left
    // edge and "top" the right edge.
    YScale::new(
        domain,
        Frame {
            left: 0.,
            top: frame.right(),
            width: 0.,
            height: frame.left - frame.right(),
        },
    )
}

impl IntoElement for BarPlot {
    type Element = PlotElement<Self>;
    fn into_element(self) -> Self::Element {
        PlotElement::new(self)
    }
}

impl Plot for BarPlot {
    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn prepaint(
        &mut self,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<AnyElement> {
        let g = self.geometry(&bounds, window);
        let layout = Layout {
            centres: g.centres.clone(),
            bands: g.bands.clone(),
        };
        publish(&self.shared, layout, window, cx);
        self.geo = Some(g);
        keyboard_card(
            &self.chart,
            self.focused,
            false,
            &self.shared,
            &self.palette,
            true,
            None,
            bounds,
            window,
            cx,
        )
    }

    fn paint(&mut self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
        let Some(g) = self.geo.take() else { return };
        let p = self.palette;
        let origin = bounds.origin;
        let mut labels = Vec::new();
        match &g.kind {
            BarKind::Budget {
                headings,
                bars,
                width,
            } => {
                for (y, words) in headings {
                    labels.push(
                        Text::new(words.clone(), point(px(0.), px(*y)), p.secondary)
                            .font_size(px(11.))
                            .font_weight(gpui::FontWeight::SEMIBOLD),
                    );
                }
                for r in bars {
                    paint_budget_marks(
                        &r.marks,
                        Bounds::new(
                            origin + point(px(0.), px(r.top + BUDGET_BAR_Y)),
                            size(px(*width), px(BUDGET_BAR_H)),
                        ),
                        &p,
                        window,
                    );
                    labels.push(
                        Text::new(r.name.clone(), point(px(0.), px(r.top + 1.)), p.text)
                            .font_size(px(12.)),
                    );
                    labels.push(
                        Text::new(
                            r.amounts.clone(),
                            point(px(*width), px(r.top + 1.)),
                            if r.over { p.negative } else { p.secondary },
                        )
                        .font_size(px(12.))
                        .align(TextAlign::Right),
                    );
                }
            }
            BarKind::Spending {
                rows,
                names,
                x,
                zero,
                value_x,
            } => {
                for (i, r) in rows.iter().enumerate() {
                    let (top, h) = g.bands[i];
                    let colour = if r.rest {
                        p.secondary
                    } else if r.value.is_negative() {
                        p.negative
                    } else {
                        p.accent
                    };
                    window.paint_quad(
                        fill(
                            Bounds::new(
                                origin + point(px(zero.min(x[i])), px(top)),
                                size(px((x[i] - zero).abs().max(1.)), px(h)),
                            ),
                            colour,
                        )
                        .corner_radii(px(3.)),
                    );
                    labels.push(
                        Text::new(
                            names[i].clone(),
                            point(px(0.), px(top + h / 2. - 7.)),
                            p.text,
                        )
                        .font_size(px(12.)),
                    );
                    labels.push(
                        Text::new(
                            r.value.display(),
                            point(px(*value_x), px(top + h / 2. - 7.)),
                            p.text,
                        )
                        .font_size(px(12.))
                        .align(TextAlign::Right),
                    );
                }
            }
        }
        PlotLabel::new(labels).paint(&bounds, window, cx);
        self.geo = Some(g);
    }

    fn tooltip_state(
        &self,
        position: Point<Pixels>,
        _bounds: Bounds<Pixels>,
        _cx: &App,
    ) -> Option<TooltipState> {
        let g = self.geo.as_ref()?;
        let y = position.y.as_f32();
        let i = g
            .bands
            .iter()
            .position(|(top, h)| y < top + h + 5.)
            .unwrap_or(g.bands.len().checked_sub(1)?);
        let c = *g.centres.get(i)?;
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
        let card = self.chart.card(state.index)?;
        let thickness = self
            .geo
            .as_ref()
            .and_then(|g| g.bands.get(state.index))
            .map(|b| b.1)
            .unwrap_or(16.);
        Some(
            card_tooltip(&card, &self.palette, cursor, bounds.size)
                .cross_line(
                    CrossLine::new(state.cross_line)
                        .horizontal()
                        .band(px(thickness + 6.)),
                )
                .into_any_element(),
        )
    }
}

/// A common baseline across a spending report's monthly server totals. Negative
/// spending (refunds) extends below zero. The labels remain the exact read values.
pub struct MonthBars {
    scale: YScale,
    palette: Palette,
}
impl MonthBars {
    pub fn new(values: impl Iterator<Item = Decimal>, cx: &App) -> Self {
        let scale = YScale::new(
            values.chain([Decimal::ZERO]),
            Frame {
                left: 0.,
                top: 0.,
                width: 36.,
                height: 96.,
            },
        );
        Self {
            scale,
            palette: Palette::new(&crate::appearance::tokens(cx)),
        }
    }
    pub fn bar(&self, value: Decimal, selected: bool) -> gpui::Div {
        use gpui::{div, prelude::*};
        let zero = self.scale.y(Decimal::ZERO);
        let y = self.scale.y(value);
        let colour = if selected {
            self.palette.accent
        } else {
            self.palette.secondary
        };
        div()
            .w_full()
            .h(px(98.))
            .relative()
            .child(
                div()
                    .absolute()
                    .left_0()
                    .top(px(zero))
                    .w_full()
                    .h(px(1.))
                    .bg(self.palette.border),
            )
            .child(
                div()
                    .absolute()
                    .left(gpui::relative(0.2))
                    .top(px(y.min(zero)))
                    .w(gpui::relative(0.6))
                    .rounded_sm()
                    .h(px((zero - y).abs()))
                    .bg(colour),
            )
    }
}
