//! The drawing: two plots on `gpui-component`'s plot layer, one for dated lines (Balance, Net
//! worth) and one for category bars (Spending, Budget). Scales, axis labels, bars, the hover
//! tracking and the hover card are the plot layer's; the dashed forecast, the estimate band and
//! the below-zero colouring are drawn with GPUI paths here, where the layer falls short
//! (DESIGN.md §9). Colours come from the desktop's theme tokens only.

use super::geometry::{self, Frame, XScale, YScale};
use super::model::{Card, Chart, Swatch, Tone};
use super::read::{BudgetState, Money};
use crate::appearance::hsla;
use crate::report;
use crate::theme::Tokens;
use gpui::{
    AnyElement, App, Bounds, ContentMask, ElementId, Hsla, IntoElement, PathBuilder, Pixels, Point,
    TextAlign, Window, fill, point, px, size,
};
use gpui_component::plot::label::{PlotLabel, Text, truncate_text_to_width};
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
        }
    }

    pub fn swatch(&self, s: Swatch) -> Hsla {
        match s {
            Swatch::History | Swatch::Forecast => self.accent,
            Swatch::Band => self.accent.opacity(0.35),
            Swatch::Budget => self.border,
            Swatch::Reference => self.warning,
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
/// A scheduled day's ring on the line: 8 px across, dropped where a day is narrower than 2 px
/// (they would merge into a fringe; the row keeps them).
const RING: f32 = 8.;
const RING_MIN_DAY_PX: f32 = 2.;
/// The active point: 8 px, grown to 12 px on a chart that marks scheduled days, over the
/// rings' 8.
const ACTIVE_DOT: f32 = 8.;
const ACTIVE_DOT_SCHEDULED: f32 = 12.;

/// A round mark: a filled circle with an outline.
fn ring(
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
    /// Per item: the band's (low, high) y.
    band: Vec<Option<(f32, f32)>>,
    /// Reference lines: y, label.
    refs: Vec<(f32, String)>,
    zero: Option<f32>,
    negative: bool,
    ticks: Vec<(f32, String)>,
    /// The scheduled days (#36): the pointer snaps to them and the row marks them.
    scheduled: Vec<usize>,
    /// The scheduled days ringed on the line: not today's (its own point), not the extreme's
    /// (its dot says it), none where a day is under 2 px wide.
    rings: Vec<usize>,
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
        let domain = values
            .iter()
            .copied()
            .chain(bands.iter().flatten().flat_map(|(l, h)| [*l, *h]))
            .chain(refs.iter().map(|r| r.0));
        let y = YScale::new(domain, frame);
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
        // Rings where a day is at least 2 px wide (the web's rule, by pixels a day).
        let span = first
            .zip(last)
            .map(|(f, l)| (l.ordinal() - f.ordinal()).max(1))
            .unwrap_or(1);
        let day_px = frame.width / span as f32;
        let (today, extreme) = match &*self.chart {
            Chart::Balance(b) => (b.today_index(), b.extreme().and_then(|m| m.index)),
            _ => (None, None),
        };
        let rings = if day_px < RING_MIN_DAY_PX {
            Vec::new()
        } else {
            scheduled
                .iter()
                .copied()
                .filter(|&i| Some(i) != today && Some(i) != extreme)
                .collect()
        };
        let row = (!scheduled.is_empty()).then(|| frame.bottom() + ROW_TOP);
        LineGeo {
            scheduled,
            rings,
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

        // Scheduled days (#36): an 8 px ring on the line at each.
        for &i in &g.rings {
            if let (Some(&x), Some(&y)) = (g.xs.get(i), g.ys.get(i)) {
                window.paint_quad(ring(
                    origin + point(px(x), px(y)),
                    RING,
                    p.surface,
                    p.accent,
                    1.75,
                ));
            }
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

/// One row of a bar chart, as the read sent it.
struct BarRow {
    name: String,
    /// The amount the bar's length shows (spent, or actual).
    value: Money,
    /// Budget: the budget track, scheduled still to come, the even-pace mark, the state.
    budget: Option<Money>,
    scheduled: Option<Money>,
    pace: Option<Money>,
    state: Option<BudgetState>,
    /// Spending's "Everything else".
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
                budget: None,
                scheduled: None,
                pace: None,
                state: None,
                rest: false,
            })
            .chain(s.everything_else.iter().map(|r| BarRow {
                name: "Everything else".into(),
                value: r.total.clone(),
                budget: None,
                scheduled: None,
                pace: None,
                state: None,
                rest: true,
            }))
            .collect(),
        Chart::Budget(b) => b
            .groups
            .iter()
            .flat_map(|g| &g.bars)
            .map(|b| BarRow {
                name: b.name.clone(),
                value: b.actual.clone(),
                budget: Some(b.budget.clone()),
                scheduled: b.scheduled_remaining.clone(),
                pace: b.expected_to_date.clone(),
                state: Some(b.state),
                rest: false,
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// The height of one bar row.
pub const BAR_ROW: f32 = 30.;

pub struct BarPlot {
    pub id: ElementId,
    pub chart: Rc<Chart>,
    pub palette: Palette,
    pub focused: Option<usize>,
    pub shared: Shared,
    geo: Option<BarGeo>,
}

struct BarGeo {
    rows: Vec<BarRow>,
    names: Vec<gpui::SharedString>,
    /// Per row: band top, band height.
    bands: Vec<(f32, f32)>,
    x: Vec<f32>,
    zero: f32,
    budget: Vec<Option<f32>>,
    scheduled_end: Vec<Option<f32>>,
    pace: Vec<Option<f32>>,
    value_x: f32,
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

    /// The plot's height for a chart (one row per bar).
    pub fn height(chart: &Chart) -> f32 {
        bar_rows(chart).len().max(1) as f32 * BAR_ROW + 8.
    }

    fn geometry(&self, bounds: &Bounds<Pixels>, window: &mut Window) -> BarGeo {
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
        let domain = std::iter::once(Decimal::ZERO).chain(rows.iter().flat_map(|r| {
            [
                Some(dec(&r.value)),
                r.budget.as_ref().map(dec),
                r.pace.as_ref().map(dec),
            ]
            .into_iter()
            .flatten()
        }));
        let xs = horizontal(domain, frame);
        let font = px(12.);
        let names = rows
            .iter()
            .map(|r| truncate_text_to_width(&r.name.clone().into(), font, name_w - 8., window))
            .collect();
        let bands = (0..rows.len())
            .map(|i| (4. + i as f32 * BAR_ROW + 5., BAR_ROW - 10.))
            .collect();
        let zero = xs.y(Decimal::ZERO);
        BarGeo {
            names,
            bands,
            x: rows.iter().map(|r| xs.y(dec(&r.value))).collect(),
            zero,
            budget: rows
                .iter()
                .map(|r| r.budget.as_ref().map(|b| xs.y(dec(b))))
                .collect(),
            // Scheduled still to come extends the actual bar by its own length.
            scheduled_end: rows
                .iter()
                .map(|r| {
                    r.scheduled
                        .as_ref()
                        .map(|s| (xs.y(dec(&r.value)) + xs.y(dec(s)) - zero).min(right))
                })
                .collect(),
            pace: rows
                .iter()
                .map(|r| r.pace.as_ref().map(|p| xs.y(dec(p))))
                .collect(),
            value_x: w - 4.,
            rows,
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
            centres: g
                .bands
                .iter()
                .zip(&g.x)
                .map(|((top, h), x)| point(px(x.max(g.zero)), px(top + h / 2.)))
                .collect(),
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
        for (i, r) in g.rows.iter().enumerate() {
            let (top, h) = g.bands[i];
            let quad = |x0: f32, x1: f32, top: f32, h: f32| {
                Bounds::new(
                    origin + point(px(x0.min(x1)), px(top)),
                    size(px((x1 - x0).abs().max(1.)), px(h)),
                )
            };
            if let Some(bx) = g.budget[i] {
                window.paint_quad(
                    fill(quad(g.zero, bx, top, h), p.border.opacity(0.45)).corner_radii(px(3.)),
                );
            }
            let colour = match r.state {
                Some(BudgetState::Over) => p.negative,
                Some(BudgetState::ProjectedOver) => p.warning,
                _ if r.rest => p.secondary,
                _ if r.value.is_negative() => p.negative,
                _ => p.accent,
            };
            if let Some(end) = g.scheduled_end[i] {
                window.paint_quad(fill(
                    quad(g.x[i], end, top + h * 0.2, h * 0.6),
                    colour.opacity(0.35),
                ));
            }
            window.paint_quad(
                fill(
                    quad(
                        g.zero,
                        g.x[i],
                        top + if r.budget.is_some() { h * 0.2 } else { 0. },
                        if r.budget.is_some() { h * 0.6 } else { h },
                    ),
                    colour,
                )
                .corner_radii(px(3.)),
            );
            if let Some(px_) = g.pace[i] {
                window.paint_quad(fill(quad(px_ - 1., px_ + 1., top - 3., h + 6.), p.warning));
            }
            labels.push(
                Text::new(
                    g.names[i].clone(),
                    point(px(0.), px(top + h / 2. - 7.)),
                    p.text,
                )
                .font_size(px(12.)),
            );
            labels.push(
                Text::new(
                    r.value.display(),
                    point(px(g.value_x), px(top + h / 2. - 7.)),
                    p.text,
                )
                .font_size(px(12.))
                .align(TextAlign::Right),
            );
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
        let (top, h) = g.bands[i];
        let c = point(px(g.x[i].max(g.zero)), px(top + h / 2.));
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
