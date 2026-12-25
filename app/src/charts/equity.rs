//! The equity chart (DESIGN.md §9; the web's `components/EquityCard.tsx`): a property's value
//! split into what is owed on the loans it secures and the equity above it, as the server's
//! equity read (`GET /accounts/{id}/equity`, `series`) sends them. Lighter after today, where
//! the read projects.
//!
//! A chart like the others: a value axis, a legend, and a keyboard list of the sampled days (←
//! →, j k, Page Up and Down a year, Home and End) with the same day card on hover and on the
//! focused day: the value and what is owed that day, as the read has them.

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
    NextDay, PrevDay, SelectFirst, SelectLast, SelectNext, SelectPageDown, SelectPageUp, SelectPrev,
};
use crate::ui;
use gpui::{
    AccessibleAction, AnyElement, App, Bounds, Context, Div, ElementId, FocusHandle, IntoElement,
    Pixels, Point, Render, Role, Stateful, TextAlign, Window, div, point, prelude::*, px,
};
use gpui_component::plot::label::{PlotLabel, Text};
use gpui_component::plot::shape::Area;
use gpui_component::plot::tooltip::{CrossLine, Tooltip};
use gpui_component::plot::{
    AxisText, Curve, Grid, Plot, PlotAxis, PlotElement, PlotHover, TooltipState,
};
use rust_decimal::Decimal;
use serde_json::Value;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// The equity read's series.
#[derive(Clone, Debug)]
pub struct Equity {
    pub as_of: Day,
    pub currency: String,
    pub days: Vec<Day>,
    pub value: Vec<Money>,
    pub owed: Vec<Money>,
}

impl Equity {
    /// `None` when the read has fewer than two days to draw.
    pub fn parse(v: &Value) -> Option<Equity> {
        let mut e = Equity {
            as_of: Day::parse(v["as_of"].as_str()?)?,
            currency: v["currency"].as_str().unwrap_or("USD").to_string(),
            days: vec![],
            value: vec![],
            owed: vec![],
        };
        for p in v["series"].as_array()? {
            e.days.push(Day::parse(p["date"].as_str()?)?);
            e.value.push(Money::parse(p["value"].as_str()?)?);
            e.owed.push(Money::parse(p["owed"].as_str()?)?);
        }
        (e.days.len() > 1).then_some(e)
    }

    /// The day card's rows: the value and what is owed that day.
    pub fn card(&self, i: usize) -> [(&'static str, String); 2] {
        [
            ("Value", self.value[i].amount().display_in(&self.currency)),
            ("Owed", self.owed[i].amount().display_in(&self.currency)),
        ]
    }

    pub fn spoken(&self, i: usize) -> String {
        let [a, b] = self.card(i);
        format!(
            "{}, {} {}, {} {}",
            words::day(&self.days[i]),
            a.0,
            a.1,
            b.0,
            b.1
        )
    }

    /// The read projects past today.
    pub fn projected(&self) -> bool {
        self.days.last().is_some_and(|d| *d > self.as_of)
    }
}

#[derive(Clone, Default)]
struct Shared {
    hovered: Rc<Cell<Option<usize>>>,
    centres: Rc<RefCell<Vec<Point<Pixels>>>>,
}

const PAGE: isize = 12;

/// The chart a property's Equity card embeds.
pub struct EquityPlot {
    data: Option<Rc<Equity>>,
    selected: usize,
    focus: FocusHandle,
    shared: Shared,
}

impl EquityPlot {
    pub fn new(cx: &mut Context<Self>) -> Self {
        EquityPlot {
            data: None,
            selected: 0,
            focus: cx.focus_handle().tab_stop(true),
            shared: Shared::default(),
        }
    }

    pub fn set(&mut self, read: &Value, cx: &mut Context<Self>) {
        self.data = Equity::parse(read).map(Rc::new);
        if let Some(d) = &self.data {
            self.selected = d.days.iter().rposition(|x| *x <= d.as_of).unwrap_or(0);
        }
        cx.notify();
    }

    pub fn equity(&self) -> Option<&Equity> {
        self.data.as_deref()
    }

    fn select(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(d) = &self.data else { return };
        let index = index.min(d.days.len() - 1);
        if self.selected != index {
            self.selected = index;
            crate::report::event(
                cx,
                "chart_step",
                serde_json::json!({"chart": "equity", "item": index, "label": d.spoken(index)}),
            );
            cx.notify();
        }
    }

    fn step_by(&mut self, by: isize, cx: &mut Context<Self>) {
        self.select(self.selected.saturating_add_signed(by), cx);
    }
}

fn legend(p: &Palette) -> Stateful<Div> {
    let key = |label: &'static str, colour: gpui::Hsla| {
        div()
            .flex()
            .items_center()
            .gap(px(6.))
            .child(div().w(px(20.)).h(px(10.)).bg(colour))
            .child(label)
    };
    div()
        .id("equity-legend")
        .role(Role::Group)
        .aria_label("Chart legend")
        .flex()
        .flex_wrap()
        .gap_x_4()
        .text_xs()
        .text_color(p.secondary)
        .child(key("Equity", p.positive.opacity(0.85)))
        .child(key("Owed", p.secondary.opacity(0.5)))
}

impl Render for EquityPlot {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = Palette::new(&tokens(cx));
        let focus = self.focus.clone();
        let focused = focus.contains_focused(window, cx);
        let Some(data) = self.data.clone() else {
            return div().id("equity-chart-empty");
        };
        let selected = self.selected.min(data.days.len() - 1);
        let centre = self.shared.centres.borrow().get(selected).copied();
        let point_node = div()
            .id("equity-chart-point")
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
        let summary = format!(
            "Property value split into equity and owed from {} through {}",
            words::day(&data.days[0]),
            words::day(data.days.last().expect("two days"))
        );
        div()
            .id("equity-chart")
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .id("equity-chart-plot")
                    .debug_selector(|| "equity-chart-plot".into())
                    .role(Role::ListBox)
                    .aria_label(summary)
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
                    .on_click(cx.listener(|this, _, window, cx| {
                        window.focus(&this.focus, cx);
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
                    .h(px(200.))
                    .rounded_md()
                    .border_2()
                    .border_color(ui::focus_border(focused, cx))
                    .child(EquityDrawing {
                        data: data.clone(),
                        palette,
                        focused: focused.then_some(selected),
                        shared: self.shared.clone(),
                        geo: None,
                    })
                    .child(point_node),
            )
            .child(legend(&palette))
    }
}

struct EquityDrawing {
    data: Rc<Equity>,
    palette: Palette,
    focused: Option<usize>,
    shared: Shared,
    geo: Option<Geo>,
}

struct Geo {
    frame: Frame,
    xs: Vec<f32>,
    value: Vec<f32>,
    owed: Vec<f32>,
    base: f32,
    y: YScale,
    axis: Vec<axis::AxisLine>,
    ticks: Vec<(f32, String)>,
    today: f32,
}

impl EquityDrawing {
    fn geometry(&self, bounds: &Bounds<Pixels>) -> Geo {
        let frame = Frame {
            left: 12.,
            top: 22.,
            width: (bounds.size.width.as_f32() - 24.).max(1.),
            height: (bounds.size.height.as_f32() - 47.).max(1.),
        };
        let d = &self.data;
        let x = XScale::new(d.days.iter().map(Day::ordinal), frame);
        let values = d.value.iter().chain(&d.owed).map(Money::decimal);
        let (y, lo, hi) = YScale::padded(values.chain([Decimal::ZERO]), frame);
        let axis = axis::lines(lo, hi, y.y(lo) - y.y(hi), |v| {
            words::compact(v, &d.currency)
        });
        let ticks = geometry::month_ticks(&d.days[0], d.days.last().expect("two"), frame.width)
            .into_iter()
            .map(|t| (x.x(t.day), t.label))
            .collect();
        Geo {
            frame,
            xs: d.days.iter().map(|day| x.x(day.ordinal())).collect(),
            value: d.value.iter().map(|v| y.y(v.decimal())).collect(),
            owed: d.owed.iter().map(|v| y.y(v.decimal())).collect(),
            base: y.y(Decimal::ZERO),
            y,
            axis,
            ticks,
            today: x.x(d.as_of.ordinal()),
        }
    }

    fn centre(g: &Geo, i: usize) -> Point<Pixels> {
        point(px(g.xs[i]), px(g.value[i]))
    }

    fn tooltip_at(&self, i: usize, cursor: Point<Pixels>, within: gpui::Size<Pixels>) -> Tooltip {
        let [a, b] = self.data.card(i);
        Tooltip::new(cursor, within)
            .gap(px(12.))
            .title(words::day(&self.data.days[i]))
            .row(self.palette.positive, a.0, a.1)
            .row(self.palette.secondary, b.0, b.1)
    }
}

impl IntoElement for EquityDrawing {
    type Element = PlotElement<Self>;
    fn into_element(self) -> Self::Element {
        PlotElement::new(self)
    }
}

impl Plot for EquityDrawing {
    fn id(&self) -> Option<ElementId> {
        Some("equity-chart-drawing".into())
    }

    fn prepaint(
        &mut self,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<AnyElement> {
        let g = self.geometry(&bounds);
        let centres: Vec<_> = (0..g.xs.len()).map(|i| Self::centre(&g, i)).collect();
        if *self.shared.centres.borrow() != centres {
            *self.shared.centres.borrow_mut() = centres;
            let view = window.current_view();
            cx.notify(view);
        }
        let mut children = Vec::new();
        if let (Some(i), None) = (self.focused, self.shared.hovered.get()) {
            let c = Self::centre(&g, i);
            let mut el = self
                .tooltip_at(i, c, bounds.size)
                .glide(false)
                .progress(1.0)
                .cross_line(CrossLine::new(c))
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
        // Past today and after it: the same bands, lighter where the read projects.
        let split = g.xs.iter().rposition(|x| *x <= g.today).unwrap_or(0);
        for (range, strength) in [(0..split + 1, 1.0), (split..g.xs.len(), 0.5)] {
            if range.len() < 2 {
                continue;
            }
            let pts: Vec<(f32, f32, f32)> =
                range.map(|i| (g.xs[i], g.owed[i], g.value[i])).collect();
            Area::new()
                .data(pts.clone())
                .x(|q| Some(q.0))
                .y0(g.base)
                .y1(|q| Some(q.1))
                .fill(p.secondary.opacity(0.45 * strength))
                .curve(Curve::StepAfter)
                .paint(&bounds, window);
            // The equity band: from what is owed up to the value.
            for w in pts.windows(2) {
                let (x0, owed, value) = w[0];
                let x1 = w[1].0;
                let (top, bottom) = (value.min(owed), value.max(owed));
                window.paint_quad(gpui::fill(
                    Bounds::new(
                        bounds.origin + point(px(x0), px(top)),
                        gpui::size(px((x1 - x0).max(0.5)), px((bottom - top).max(0.))),
                    ),
                    p.positive.opacity(0.8 * strength),
                ));
            }
        }
        Grid::new()
            .x([px(g.today)])
            .stroke(p.secondary.opacity(0.6))
            .dash_array(&[px(2.), px(3.)])
            .paint(&bounds, window);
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
        Some(TooltipState::new(i, Self::centre(g, i), vec![]))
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
        Some(
            self.tooltip_at(state.index, cursor, bounds.size)
                .cross_line(CrossLine::new(state.cross_line))
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_card_is_the_reads_value_and_owed() {
        let r = json!({"as_of": "2026-12-24", "currency": "USD", "series": [
            {"date": "2026-11-01", "value": "462500.00", "owed": "285630.77"},
            {"date": "2026-12-24", "value": "462500.00", "owed": "284704.35"},
            {"date": "2027-06-01", "value": "462500.00", "owed": "280000.00"}
        ]});
        let e = Equity::parse(&r).unwrap();
        assert!(e.projected());
        assert_eq!(
            e.card(1),
            [
                ("Value", "$462,500.00".into()),
                ("Owed", "$284,704.35".into())
            ]
        );
        assert!(Equity::parse(&json!({"as_of": "2026-12-24", "series": []})).is_none());
    }
}
