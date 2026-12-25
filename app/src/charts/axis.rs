//! The value axis every dated chart draws (DESIGN.md §17.4, review finding X16): faint grid
//! lines at the plot's highest and lowest value, the read's own extremes, labelled in short
//! form ("$18.7k", "$14.6k") as the web's charts do, and one round value between them where it
//! has room ("$16k"). The labelled values are the read's range; the round step is geometry
//! (a whole 1, 2 or 5 times a power of ten, built exactly), never a figure of the read's.

use super::draw::Palette;
use gpui::{App, Bounds, Hsla, Pixels, TextAlign, Window, fill, point, px, size};
use gpui_component::plot::Grid;
use gpui_component::plot::label::{PlotLabel, Text, measure_text_width};
use rust_decimal::Decimal;

/// Which line of the axis: the plot's high, its low, or the round step between.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    High,
    Low,
    Step,
}

/// One labelled line of the value axis.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AxisLine {
    pub value: Decimal,
    pub label: String,
    pub edge: Edge,
}

/// How near (pixels) a round step may come to the high's or the low's line, so the labels
/// never crowd each other; and never nearer than a quarter of the span, so the step reads as the
/// middle of the axis.
const CLEAR: f32 = 18.;
const CLEAR_SHARE: f32 = 0.25;

/// The axis for values from `lo` to `hi` drawn `pixels` apart: the high, the low (when it
/// differs) and the roundest value between them that keeps clear of both. `label` writes
/// each value ("$9k", "2.5%").
pub fn lines(
    lo: Decimal,
    hi: Decimal,
    pixels: f32,
    label: impl Fn(Decimal) -> String,
) -> Vec<AxisLine> {
    let mut out = vec![AxisLine {
        value: hi,
        label: label(hi),
        edge: Edge::High,
    }];
    if hi <= lo {
        return out;
    }
    out.push(AxisLine {
        value: lo,
        label: label(lo),
        edge: Edge::Low,
    });
    if let Some(step) = round_step(lo, hi, pixels) {
        out.push(AxisLine {
            value: step,
            label: label(step),
            edge: Edge::Step,
        });
    }
    out
}

/// The roundest value strictly between `lo` and `hi`, clear of each by [`CLEAR`] pixels and a
/// quarter of the span: the
/// largest unit (1, 2 or 5 times a power of ten, from five trillion down to a millionth) with a
/// multiple there, the multiple nearest their middle.
pub fn round_step(lo: Decimal, hi: Decimal, pixels: f32) -> Option<Decimal> {
    let span = hi - lo;
    if span <= Decimal::ZERO || pixels < 3. * CLEAR {
        return None;
    }
    let middle = (lo + hi) / Decimal::TWO;
    // Pixels between `a` and `b` (a ≤ b): a dimensionless share of the plot's height.
    let apart = |a: Decimal, b: Decimal| {
        use rust_decimal::prelude::ToPrimitive as _;
        ((b - a) / span).to_f32().unwrap_or(0.) * pixels
    };
    for power in (-6..=12).rev() {
        let ten = if power >= 0 {
            Decimal::from(10i64.pow(power as u32))
        } else {
            Decimal::new(1, (-power) as u32)
        };
        for m in [5, 2, 1] {
            let unit = ten * Decimal::from(m);
            let v = (middle / unit).round() * unit;
            let clear = CLEAR.max(pixels * CLEAR_SHARE);
            if v > lo && v < hi && apart(lo, v) >= clear && apart(v, hi) >= clear {
                return Some(v.normalize());
            }
        }
    }
    None
}

/// The axis labels' size, as the date axis'.
pub const LABEL_SIZE: f32 = 10.;

/// Paint the axis' lines across the plot (the step fainter), behind the marks.
pub fn paint_grid(
    lines: &[AxisLine],
    y: impl Fn(Decimal) -> f32,
    palette: &Palette,
    bounds: &Bounds<Pixels>,
    window: &mut Window,
) {
    for line in lines {
        Grid::new()
            .y([px(y(line.value))])
            .stroke(if line.edge == Edge::Step {
                palette.border.opacity(0.55)
            } else {
                palette.border
            })
            .paint(bounds, window);
    }
}

/// Paint the axis' labels at `left`, each above its line over a patch of `backing`, after the
/// marks, so a line never runs through the digits (the web haloes them). A label within 14 px
/// of a y in `avoid` (a labelled reference line, the extreme's label) is left out; its grid
/// line stays.
#[allow(clippy::too_many_arguments)]
pub fn paint_labels(
    lines: &[AxisLine],
    y: impl Fn(Decimal) -> f32,
    left: f32,
    avoid: &[f32],
    palette: &Palette,
    backing: Hsla,
    bounds: &Bounds<Pixels>,
    window: &mut Window,
    cx: &mut App,
) {
    let origin = bounds.origin;
    let mut texts = Vec::new();
    for line in lines {
        let at = y(line.value);
        if avoid.iter().any(|a| (a - at).abs() < 14.) {
            continue;
        }
        let top = at - LABEL_SIZE - 4.;
        let width = measure_text_width(&line.label.clone().into(), px(LABEL_SIZE), window);
        window.paint_quad(
            fill(
                Bounds::new(
                    origin + point(px(left - 2.), px(top)),
                    size(px(width + 4.), px(LABEL_SIZE + 3.)),
                ),
                backing.opacity(0.85),
            )
            .corner_radii(px(2.)),
        );
        texts.push(
            Text::new(
                line.label.clone(),
                point(px(left), px(top)),
                palette.secondary,
            )
            .font_size(px(LABEL_SIZE))
            .align(TextAlign::Left),
        );
    }
    PlotLabel::new(texts).paint(bounds, window, cx);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::str::FromStr as _;

    fn d(s: &str) -> Decimal {
        Decimal::from_str(s).unwrap()
    }

    #[test]
    fn the_step_is_the_roundest_value_clear_of_both_edges() {
        assert_eq!(
            round_step(d("14640.00"), d("18749.99"), 120.),
            Some(d("16000"))
        );
        assert_eq!(
            round_step(d("1819.16"), d("6523.97"), 120.),
            Some(d("5000"))
        );
        assert_eq!(round_step(d("-0.02"), d("0.081234"), 140.), Some(d("0.05")));
        assert_eq!(
            round_step(d("24234.87"), d("31600"), 120.),
            Some(d("28000"))
        );
        // Too short a plot for three labels: none between.
        assert_eq!(round_step(d("0"), d("100"), 40.), None);
        assert_eq!(round_step(d("5"), d("5"), 140.), None);
    }

    #[test]
    fn lines_label_the_reads_high_and_low_and_the_step() {
        let l = lines(d("14640.00"), d("18749.99"), 120., |v| {
            super::super::words::compact(v, "USD")
        });
        let labels: Vec<_> = l.iter().map(|l| (l.label.as_str(), l.edge)).collect();
        assert_eq!(
            labels,
            [
                ("$18.7k", Edge::High),
                ("$14.6k", Edge::Low),
                ("$16k", Edge::Step)
            ]
        );
        assert_eq!(l[0].value, d("18749.99"));
        // A flat series: one line.
        assert_eq!(lines(d("5"), d("5"), 120., |v| v.to_string()).len(), 1);
    }
}
