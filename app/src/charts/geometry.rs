//! Pixel geometry for the charts: where each read value goes. Presentation only (purser decision
//! 335: "bar geometry stays the app's"): positions come from `gpui-component`'s plot scales on
//! exact decimals ([`ScaleLinear<Decimal>`]), so an amount becomes a number only as a pixel
//! position and no figure is derived here.

use super::read::Day;
use gpui_component::plot::scale::{Scale as _, ScaleLinear};
use rust_decimal::Decimal;

/// The area the marks are drawn in, inside the plot's padding.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    pub left: f32,
    pub top: f32,
    pub width: f32,
    pub height: f32,
}

impl Frame {
    pub fn bottom(&self) -> f32 {
        self.top + self.height
    }

    pub fn right(&self) -> f32 {
        self.left + self.width
    }
}

/// A y scale over every value the plot shows (points, band edges, reference lines), larger
/// values higher. A flat domain (one value) sits in the middle.
pub struct YScale {
    scale: ScaleLinear<Decimal>,
    frame: Frame,
}

impl YScale {
    pub fn new(values: impl IntoIterator<Item = Decimal>, frame: Frame) -> Self {
        YScale {
            scale: ScaleLinear::new(values, [frame.bottom(), frame.top]),
            frame,
        }
    }

    /// [`YScale::new`] with headroom, as the web's line charts: 8% of the values' span above
    /// the highest and below the lowest (a flat series a tenth of its value, at least 1), so
    /// the line and the value axis' high and low lines keep off the plot's edges. Also gives
    /// the lowest and highest value (the axis labels them). Geometry only.
    pub fn padded(
        values: impl IntoIterator<Item = Decimal>,
        frame: Frame,
    ) -> (Self, Decimal, Decimal) {
        let (mut lo, mut hi) = (None::<Decimal>, None::<Decimal>);
        for v in values {
            lo = Some(lo.map_or(v, |l| l.min(v)));
            hi = Some(hi.map_or(v, |h| h.max(v)));
        }
        let (lo, hi) = (lo.unwrap_or_default(), hi.unwrap_or_default());
        let span = hi - lo;
        let pad = if span.is_zero() {
            (hi.abs() / Decimal::TEN).max(Decimal::ONE)
        } else {
            span * Decimal::new(8, 2)
        };
        (Self::new([lo - pad, hi + pad], frame), lo, hi)
    }

    pub fn y(&self, v: Decimal) -> f32 {
        self.scale
            .tick(&v)
            .unwrap_or(self.frame.top + self.frame.height / 2.0)
    }
}

/// An x scale over calendar days, so x spacing follows the calendar where the sampled dates
/// are not evenly spaced. One day only sits in the middle.
pub struct XScale {
    first: i64,
    span: i64,
    frame: Frame,
}

impl XScale {
    pub fn new(days: impl IntoIterator<Item = i64>, frame: Frame) -> Self {
        let (mut lo, mut hi) = (i64::MAX, i64::MIN);
        for d in days {
            lo = lo.min(d);
            hi = hi.max(d);
        }
        if lo > hi {
            (lo, hi) = (0, 0);
        }
        XScale {
            first: lo,
            span: hi - lo,
            frame,
        }
    }

    pub fn x(&self, day: i64) -> f32 {
        if self.span == 0 {
            return self.frame.left + self.frame.width / 2.0;
        }
        // Day counts are whole numbers far below f32's exact range (geometry, not money).
        self.frame.left + (day - self.first) as f32 / self.span as f32 * self.frame.width
    }
}

/// The item nearest pixel `px` horizontally (`xs` ascending). Two points on one day (today's
/// balance, then the forecast's day 0) read as the later, as on the web.
pub fn nearest(xs: &[f32], px: f32) -> Option<usize> {
    if xs.is_empty() {
        return None;
    }
    let mut at = xs.partition_point(|&x| x < px);
    if at == xs.len() || (at > 0 && (px - xs[at - 1]).abs() <= (xs[at] - px).abs()) {
        at -= 1;
    }
    while at + 1 < xs.len() && xs[at + 1] == xs[at] {
        at += 1;
    }
    Some(at)
}

/// How near, in pixels, the pointer must come to a scheduled day for the chart to snap to it
/// (#36, purser 379): half the 24 px target of its mark in the row under the axis.
pub const SNAP_PX: f32 = 12.0;

/// The item the pointer at `px` reads (#36, as the web's `snapIndex`): the nearest scheduled
/// day when one is within [`SNAP_PX`] (the later on a tie), else the nearest item.
/// `scheduled` holds indexes into `xs`.
pub fn snap(xs: &[f32], px: f32, scheduled: &[usize]) -> Option<usize> {
    let mut snapped: Option<(usize, f32)> = None;
    for &i in scheduled {
        let Some(&x) = xs.get(i) else { continue };
        let off = (x - px).abs();
        if off > SNAP_PX {
            continue;
        }
        match snapped {
            Some((at, best)) if off > best || (off == best && i < at) => {}
            _ => snapped = Some((i, off)),
        }
    }
    snapped.map(|(i, _)| i).or_else(|| nearest(xs, px))
}

/// Where a budget bar's parts end, as shares of the bar's width (0 to 1), as the web's
/// `chartBars`: each line against its own budget, on one scale for every bar so an overhang
/// compares across lines. The budget's track ends at `1 / scale` of the width, where `scale` is
/// the furthest any bar reaches past its budget (actual plus scheduled still to come, as a
/// multiple of the budget), at least 1 and at most 1.5; a bar past that is cut at the edge.
/// Geometry only: the shares are pixel positions, never shown.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BudgetShape {
    /// Where the budget ends; 0 for a zero budget (no track).
    pub track: f32,
    pub actual: f32,
    /// Where scheduled still to come ends, after the actual.
    pub scheduled_end: f32,
    /// The even-pace tick, where the read sends one.
    pub pace: Option<f32>,
}

impl BudgetShape {
    /// The shared scale for a set of bars (`bars`: budget, actual, scheduled still to come).
    pub fn scale<'a>(
        bars: impl IntoIterator<Item = (&'a Decimal, &'a Decimal, Option<&'a Decimal>)>,
    ) -> f32 {
        bars.into_iter()
            .map(|(budget, actual, scheduled)| {
                share(actual, budget) + scheduled.map_or(0., |s| share(s, budget))
            })
            .fold(1f32, f32::max)
            .min(1.5)
    }

    pub fn of(
        budget: &Decimal,
        actual: &Decimal,
        scheduled: Option<&Decimal>,
        pace: Option<&Decimal>,
        scale: f32,
    ) -> Self {
        let x = |fraction: f32| fraction.min(scale) / scale;
        let a = share(actual, budget);
        let positive = *budget > Decimal::ZERO;
        BudgetShape {
            track: if positive { x(1.) } else { 0. },
            actual: x(a),
            scheduled_end: x(a + scheduled.map_or(0., |s| share(s, budget))),
            pace: pace.filter(|_| positive).map(|p| x(share(p, budget))),
        }
    }

    /// The bar runs past its budget: a mark shows where the budget ends.
    pub fn beyond(&self) -> bool {
        self.track > 0. && self.actual.max(self.scheduled_end) > self.track + 0.001
    }
}

/// `part` as a multiple of `whole` (never below 0); a part of a zero or negative whole is
/// infinitely far when there is one.
fn share(part: &Decimal, whole: &Decimal) -> f32 {
    use rust_decimal::prelude::ToPrimitive as _;
    if *whole <= Decimal::ZERO {
        return if *part > Decimal::ZERO {
            f32::INFINITY
        } else {
            0.
        };
    }
    (part / whole).to_f32().unwrap_or(0.).max(0.)
}

/// A labelled tick on the date axis.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tick {
    pub day: i64,
    pub label: String,
}

/// Pixels a tick's label needs so its neighbour does not touch it ("Jan 2027").
const TICK_ROOM: f32 = 52.0;

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// The date axis' ticks, as the web app places them: one at each month start from `first` to
/// `last` ("Oct", and "Jan 2027" on January); every third month where a month is narrower than
/// a label; the years for a span of more than two years. Empty when the span holds no month
/// start.
pub fn month_ticks(first: &Day, last: &Day, width: f32) -> Vec<Tick> {
    let span = last.ordinal() - first.ordinal();
    if span <= 0 {
        return Vec::new();
    }
    let per_day = width / span as f32;
    let (mut y, mut m) = (first.year(), first.month());
    if first.day() != 1 {
        (y, m) = if m == 12 { (y + 1, 1) } else { (y, m + 1) };
    }
    let mut starts = Vec::new();
    while let Some(d) = Day::parse(&format!("{y:04}-{m:02}-01")) {
        if d > *last {
            break;
        }
        starts.push((d, y, m));
        (y, m) = if m == 12 { (y + 1, 1) } else { (y, m + 1) };
    }
    if span > 731 {
        let every = ((TICK_ROOM / (per_day * 365.0)).ceil() as i64).max(1);
        return starts
            .into_iter()
            .filter(|(_, y, m)| *m == 1 && y % every == 0)
            .map(|(d, y, _)| Tick {
                day: d.ordinal(),
                label: y.to_string(),
            })
            .collect();
    }
    let quarterly = per_day * 30.0 < TICK_ROOM;
    starts
        .into_iter()
        .filter(|(_, _, m)| !quarterly || (m - 1) % 3 == 0)
        .map(|(d, y, m)| Tick {
            day: d.ordinal(),
            label: if m == 1 {
                format!("Jan {y}")
            } else {
                MONTHS[(m - 1) as usize].to_string()
            },
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(s: &str) -> Day {
        Day::parse(s).unwrap()
    }

    #[test]
    fn nearest_prefers_the_later_of_two_points_on_one_day() {
        let xs = [0.0, 10.0, 20.0, 20.0, 30.0];
        assert_eq!(nearest(&xs, 19.0), Some(3));
        assert_eq!(nearest(&xs, 4.0), Some(0));
        assert_eq!(nearest(&xs, 6.0), Some(1));
        assert_eq!(nearest(&xs, 99.0), Some(4));
        assert_eq!(nearest(&[], 1.0), None);
    }

    #[test]
    fn a_scheduled_day_within_twelve_pixels_wins() {
        // Days every 4 px; days 5 (x 20) and 9 (x 36) are scheduled.
        let xs: Vec<f32> = (0..20).map(|i| i as f32 * 4.0).collect();
        let scheduled = [5, 9];
        // Nearest is day 7 (x 28), but day 5 is 8 px away and day 9 is 8 px away: the later.
        assert_eq!(snap(&xs, 28.0, &scheduled), Some(9));
        // 12 px is still within; 13 px is not, and the nearest day reads.
        assert_eq!(snap(&xs, 8.0, &scheduled), Some(5));
        assert_eq!(snap(&xs, 7.0, &scheduled), Some(2));
        assert_eq!(snap(&xs, 49.0, &scheduled), Some(12));
        // Nothing scheduled: the nearest day.
        assert_eq!(snap(&xs, 27.0, &[]), Some(7));
        assert_eq!(snap(&[], 1.0, &scheduled), None);
    }

    #[test]
    fn ticks_name_months_and_january_with_its_year() {
        let t = month_ticks(&day("2026-11-13"), &day("2027-01-12"), 600.0);
        let labels: Vec<_> = t.iter().map(|t| t.label.as_str()).collect();
        assert_eq!(labels, ["Dec", "Jan 2027"]);
    }

    #[test]
    fn long_spans_tick_years() {
        let t = month_ticks(&day("2020-03-01"), &day("2026-12-13"), 600.0);
        assert!(t.iter().all(|t| t.label.len() == 4));
        assert!(!t.is_empty());
    }

    #[test]
    fn budget_bars_share_one_scale_against_their_own_budgets() {
        let d = |s: &str| s.parse::<Decimal>().unwrap();
        let (b1, a1, b2, a2, s2) = (d("75"), d("105.62"), d("300"), d("186.40"), d("95"));
        let scale = BudgetShape::scale([(&b1, &a1, None), (&b2, &a2, Some(&s2))]);
        assert!((scale - 105.62 / 75.).abs() < 1e-4);
        let over = BudgetShape::of(&b1, &a1, None, None, scale);
        assert!((over.actual - 1.).abs() < 1e-6 && over.beyond());
        assert!((over.track - 75. / 105.62).abs() < 1e-4);
        let under = BudgetShape::of(&b2, &a2, Some(&s2), Some(&d("150")), scale);
        assert!(!under.beyond() && under.scheduled_end > under.actual);
        assert!((under.pace.unwrap() - 0.5 / scale).abs() < 1e-4);
        // A zero budget has no track; anything spent runs to the edge.
        let zero = BudgetShape::of(&d("0"), &d("5"), None, None, 1.5);
        assert_eq!((zero.track, zero.actual), (0., 1.));
        // The overhang stops at half again the budget.
        assert_eq!(BudgetShape::scale([(&b1, &d("1000"), None)]), 1.5);
    }

    #[test]
    fn scales_put_larger_values_higher_and_later_days_right() {
        let frame = Frame {
            left: 0.0,
            top: 10.0,
            width: 100.0,
            height: 80.0,
        };
        let y = YScale::new([Decimal::new(0, 0), Decimal::new(100, 0)], frame);
        assert_eq!(y.y(Decimal::new(100, 0)), 10.0);
        assert_eq!(y.y(Decimal::new(0, 0)), 90.0);
        let x = XScale::new([5, 15], frame);
        assert_eq!(x.x(10), 50.0);
        let flat = YScale::new([Decimal::new(7, 0)], frame);
        assert_eq!(flat.y(Decimal::new(7, 0)), 50.0);
        // Headroom: 8% of the span each side; the high and low come back as the values.
        let (padded, lo, hi) = YScale::padded([Decimal::new(0, 0), Decimal::new(100, 0)], frame);
        assert_eq!((lo, hi), (Decimal::new(0, 0), Decimal::new(100, 0)));
        assert!((padded.y(Decimal::new(100, 0)) - (10.0 + 80.0 * 8.0 / 116.0)).abs() < 0.01);
        let (flat, ..) = YScale::padded([Decimal::new(7, 0)], frame);
        assert_eq!(flat.y(Decimal::new(7, 0)), 50.0);
    }
}
