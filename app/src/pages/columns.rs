//! Text columns sized from the UI font (issue #49, L52).
//!
//! The UI font is the desktop's (DESIGN.md §7): Omarchy's monospace, GNOME's or Plasma's UI font,
//! at the desktop's size. A column that must show a date or an amount on one line cannot have a
//! width in fixed pixels: a wide font (JetBrains Mono, say) needs more room than the font the
//! width was chosen with. So such a column is as wide as the widest text it can hold, shaped by
//! GPUI's text system in the font and size it is drawn with ([`fit`]), and never narrower than the
//! width it had before (the layout the owner approved, where the font fits it). The widths are
//! cached per font family, size and weight; a font or scale change measures again.
//!
//! The same module carries the layout probe the desktop suite reads ([`probe`]): with
//! `PURSER_REPORT` set, the first rows of a list report where their cells were laid out
//! (`row_cells`), so a check can assert from the bounds that no cell runs into the next and a
//! date is one line.

use gpui::{
    App, Bounds, FontWeight, Global, Hsla, IntoElement, Pixels, Rems, SharedString, Styled,
    TextRun, Window, canvas, font, px,
};
use gpui_component::ActiveTheme as _;
use std::collections::{BTreeMap, HashMap};

/// The text a column must hold on one line.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Sample {
    /// A register date: "Sep 14, 2026", every month.
    Date,
    /// A short day without the year: "Sep 14", every month (the Overview's lists).
    ShortDay,
    /// A transaction's amount up to six figures, signed either way: "-$999,999.99".
    Amount,
    /// An estimate's amount as the Overview's Coming up shows it: "≈ −$999,999.99".
    Estimate,
    /// A running or account balance up to seven figures: "-$9,999,999.99".
    Balance,
}

impl Sample {
    /// The strings whose widest shaped width the column needs. Two-digit days and the widest
    /// figures, so any date or amount of the same length fits (UI fonts draw figures at one width).
    pub fn texts(self) -> Vec<String> {
        let months = 1..=12u32;
        match self {
            Sample::Date => months
                .filter_map(|m| crate::data::date_words(&format!("2026-{m:02}-28"), true))
                .collect(),
            Sample::ShortDay => months
                .map(|m| crate::overview::words::short_day(&format!("2026-{m:02}-28")))
                .collect(),
            Sample::Amount => vec!["-$999,999.99".into(), "+$999,999.99".into()],
            Sample::Estimate => vec![format!(
                "{} −$999,999.99",
                crate::overview::words::ESTIMATE_MARK
            )],
            Sample::Balance => vec!["-$9,999,999.99".into()],
        }
    }
}

/// How a column's text is drawn: its size (in rems, as the element sets it) and weight.
#[derive(Clone, Copy, Debug)]
pub struct Text {
    pub size: Rems,
    pub weight: FontWeight,
}

impl Text {
    /// `text_sm()`, regular.
    pub const SMALL: Text = Text {
        size: Rems(0.875),
        weight: FontWeight::NORMAL,
    };
    /// `text_base()`, regular.
    pub const BASE: Text = Text {
        size: Rems(1.0),
        weight: FontWeight::NORMAL,
    };
    /// `text_base()`, medium (the register's amount).
    pub const BASE_MEDIUM: Text = Text {
        size: Rems(1.0),
        weight: FontWeight::MEDIUM,
    };
    /// `text_base()`, semibold (Coming up's amount).
    pub const BASE_SEMIBOLD: Text = Text {
        size: Rems(1.0),
        weight: FontWeight::SEMIBOLD,
    };
}

/// Room for the text system's rounding at either edge, beyond the shaped width.
const SLACK: f32 = 2.0;

/// The width a column needs for `sample` drawn as `text` in the window's UI font, never less
/// than `floor` (the column's width before it was measured).
pub fn fit(sample: Sample, text: Text, floor: f32, window: &Window, cx: &mut App) -> Pixels {
    px(widest(sample, text, window, cx).max(floor))
}

/// The widest shaped width of `sample`'s texts plus [`SLACK`], from the cache when this font,
/// size and weight were measured before.
pub fn widest(sample: Sample, text: Text, window: &Window, cx: &mut App) -> f32 {
    let family = cx.theme().font_family.clone();
    let size = text.size.to_pixels(window.rem_size());
    let key = Key {
        family: family.clone(),
        size: f32::from(size).to_bits(),
        weight: text.weight.0.to_bits(),
        sample,
    };
    if let Some(w) = cx.try_global::<Widths>().and_then(|c| c.0.get(&key)) {
        return *w;
    }
    let f = gpui::Font {
        weight: text.weight,
        ..font(family)
    };
    let shaped = sample
        .texts()
        .into_iter()
        .map(|s| shaped_width(&s, &f, size, window))
        .fold(0.0_f32, f32::max);
    let w = if shaped > 0.0 {
        shaped.ceil() + SLACK
    } else {
        // A text system that shapes nothing (GPUI's test platform): the floor decides.
        0.0
    };
    cx.default_global::<Widths>().0.insert(key, w);
    w
}

fn shaped_width(s: &str, f: &gpui::Font, size: Pixels, window: &Window) -> f32 {
    let run = TextRun {
        len: s.len(),
        font: f.clone(),
        color: Hsla::default(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    f32::from(
        window
            .text_system()
            .shape_line(SharedString::from(s.to_string()), size, &[run], None)
            .width,
    )
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Key {
    family: SharedString,
    size: u32,
    weight: u32,
    sample: Sample,
}

/// The measured widths, per font family, size, weight and sample.
#[derive(Default)]
struct Widths(HashMap<Key, f32>);

impl Global for Widths {}

/// The register's measured columns, shared by the account register and the search results
/// (`register_row`): the date, the amount and the balance.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RowWidths {
    pub date: Pixels,
    pub amount: Pixels,
    pub balance: Pixels,
}

/// The widths the register had before they were measured (#7): the floors.
pub const DATE_FLOOR: f32 = 96.0;
pub const AMOUNT_FLOOR: f32 = 104.0;
pub const BALANCE_FLOOR: f32 = 116.0;

impl Default for RowWidths {
    fn default() -> Self {
        RowWidths {
            date: px(DATE_FLOOR),
            amount: px(AMOUNT_FLOOR),
            balance: px(BALANCE_FLOOR),
        }
    }
}

impl RowWidths {
    /// The register's columns in the window's UI font: the date as `date_cell` draws it
    /// (`text_sm`), the amount as `amount_cell` does (`text_base`, medium), the balance at
    /// `text_base`.
    pub fn measure(window: &Window, cx: &mut App) -> Self {
        RowWidths {
            date: fit(Sample::Date, Text::SMALL, DATE_FLOOR, window, cx),
            amount: fit(Sample::Amount, Text::BASE_MEDIUM, AMOUNT_FLOOR, window, cx),
            balance: fit(Sample::Balance, Text::BASE, BALANCE_FLOOR, window, cx),
        }
    }
}

// ---- the layout probe (desktop suite) -------------------------------------------------------------

/// How many rows of a list report their cells: the checks look at the first rows.
pub const PROBED_ROWS: usize = 3;

/// Whether the rows at `ix` of a list report their cells: only with `PURSER_REPORT` set, and
/// only the first rows, so nothing is measured or logged in normal use.
pub fn probing(ix: usize, cx: &App) -> bool {
    ix < PROBED_ROWS && crate::report::enabled(cx)
}

#[derive(Clone, Debug, PartialEq)]
struct Cell {
    bounds: Bounds<Pixels>,
    /// The cell's text shaped in the style it is drawn with, and that style's line height.
    text: Option<(f32, f32)>,
}

/// A row of a list: (list, row index).
type RowKey = (&'static str, usize);
/// A row's cells by name.
type Cells = BTreeMap<&'static str, Cell>;

#[derive(Default)]
struct Probes {
    /// The cells drawn this frame, per row.
    drawing: HashMap<RowKey, Cells>,
    /// What each row last reported (its transaction and cells), so an unchanged row is not
    /// logged again.
    reported: HashMap<RowKey, (String, Cells)>,
}

impl Global for Probes {}

/// A cell's probe: an invisible element filling its parent (taffy places an absolute child in
/// its parent's box) that records the parent's bounds as it is laid out. With `text`, it also
/// records that text's width shaped in the font and size the parent draws with and the line
/// height there, so a check can tell a clipped or wrapped text from one that fits.
pub fn probe(
    list: &'static str,
    ix: usize,
    cell: &'static str,
    text: Option<SharedString>,
) -> impl IntoElement {
    canvas(
        move |bounds, window, cx| {
            let text = text.as_ref().map(|t| {
                let style = window.text_style();
                let size = style.font_size.to_pixels(window.rem_size());
                let w = shaped_width(t, &style.font(), size, window);
                (w, f32::from(window.line_height()))
            });
            cx.default_global::<Probes>()
                .drawing
                .entry((list, ix))
                .or_default()
                .insert(cell, Cell { bounds, text });
        },
        |_, _, _, _| {},
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

/// The row's own probe, its last child (so its cells were laid out before it): reports the
/// row's cells as `row_cells` when they changed since the row last reported.
pub fn row_probe(list: &'static str, ix: usize, id: SharedString) -> impl IntoElement {
    canvas(
        move |bounds, _, cx| {
            let probes = cx.default_global::<Probes>();
            let mut cells = probes.drawing.remove(&(list, ix)).unwrap_or_default();
            cells.insert("row", Cell { bounds, text: None });
            let id = id.to_string();
            if probes.reported.get(&(list, ix)) == Some(&(id.clone(), cells.clone())) {
                return;
            }
            probes
                .reported
                .insert((list, ix), (id.clone(), cells.clone()));
            let cells: serde_json::Map<String, serde_json::Value> = cells
                .iter()
                .map(|(name, c)| {
                    let b = c.bounds;
                    let mut v = serde_json::json!({
                        "x": f32::from(b.origin.x),
                        "y": f32::from(b.origin.y),
                        "w": f32::from(b.size.width),
                        "h": f32::from(b.size.height),
                    });
                    if let Some((text_w, line_h)) = c.text {
                        v["text_w"] = text_w.into();
                        v["line_h"] = line_h.into();
                    }
                    (name.to_string(), v)
                })
                .collect();
            crate::report::event(
                cx,
                "row_cells",
                serde_json::json!({"list": list, "row": ix, "id": id, "cells": cells}),
            );
        },
        |_, _, _, _| {},
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_date_sample_has_every_month_with_a_two_digit_day() {
        let dates = Sample::Date.texts();
        assert_eq!(dates.len(), 12);
        assert!(dates.contains(&"Sep 28, 2026".to_string()));
        assert!(dates.iter().all(|d| d.len() == "Sep 28, 2026".len()));
        let days = Sample::ShortDay.texts();
        assert_eq!(days.len(), 12);
        assert!(days.contains(&"May 28".to_string()));
    }

    #[test]
    fn the_amount_samples_are_six_and_seven_figures_signed() {
        assert!(Sample::Amount.texts().contains(&"-$999,999.99".to_string()));
        assert!(Sample::Amount.texts().contains(&"+$999,999.99".to_string()));
        assert_eq!(Sample::Balance.texts(), ["-$9,999,999.99"]);
        assert_eq!(Sample::Estimate.texts(), ["≈ −$999,999.99"]);
    }
}
