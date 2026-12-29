//! The account page's layout choices (issue #50, L55), the UI-free part: whether the balance
//! chart shows and its forecast range (L135), remembered between runs, and when a short window folds it so the register keeps
//! a useful height.
//!
//! The page has one scroll region, the register; everything above it (the header, the summary
//! band, the chart, the tabs and the filters) and below it (the footer) stays put. The chart is
//! the one tall part a person can fold: Show chart / Hide chart in the header, or `g`. Their
//! choice holds on every account page and across restarts; until they make one, a window too
//! short for the chart and eight register rows folds it.

use crate::charts::read::FORECAST_RANGES;
use std::path::{Path, PathBuf};

/// The register keeps at least this many rows in view: a short window folds the chart when
/// showing it would leave fewer (the owner's "at least about 8 rows", #50).
pub const MIN_ROWS: f32 = 8.0;

/// A chart a short window folded comes back only when the register would keep half a row more
/// than [`MIN_ROWS`], so a window at the threshold does not fold and unfold it frame by frame.
const COME_BACK: f32 = 0.5;

/// Whether the person chose to show the chart (`Some(true)`) or to hide it, on any account page;
/// `None` until they do (or when the file cannot be read): then the window decides, as
/// [`too_short`] says.
pub fn load_chart_choice(dir: &Path) -> Option<bool> {
    load(dir).get("show_chart")?.as_bool()
}

/// Remember the choice. A failure keeps it for this run only.
pub fn save_chart_choice(dir: &Path, shown: bool) -> std::io::Result<()> {
    save(dir, "show_chart", shown.into())
}

/// The forecast range last chosen (`Some(None)`: Off), for the accounts that open with a forecast
/// (`cash_flow`) or for all others. `None` until the person chooses one, or for a value this app
/// does not offer.
pub fn load_forecast_choice(dir: &Path, cash_flow: bool) -> Option<Option<u32>> {
    let table = load(dir);
    let saved = table.get(forecast_key(cash_flow))?.as_str()?;
    FORECAST_RANGES
        .into_iter()
        .find(|days| forecast_word(*days) == saved)
}

/// Remember a forecast range (`None`: Off) for one of the two kinds of account.
pub fn save_forecast_choice(dir: &Path, cash_flow: bool, days: Option<u32>) -> std::io::Result<()> {
    save(dir, forecast_key(cash_flow), forecast_word(days).into())
}

fn forecast_key(cash_flow: bool) -> &'static str {
    if cash_flow {
        "forecast_cash_flow"
    } else {
        "forecast_other"
    }
}

fn forecast_word(days: Option<u32>) -> String {
    days.map_or("off".into(), |d| d.to_string())
}

/// The file's choices; none when it is missing or cannot be read.
fn load(dir: &Path) -> toml::Table {
    std::fs::read_to_string(path(dir))
        .ok()
        .and_then(|t| toml::from_str(&t).ok())
        .unwrap_or_default()
}

/// Set one choice and keep the others (written atomically).
fn save(dir: &Path, key: &str, value: toml::Value) -> std::io::Result<()> {
    let mut table = load(dir);
    table.insert(key.into(), value);
    let text = toml::to_string(&table).map_err(std::io::Error::other)?;
    std::fs::create_dir_all(dir)?;
    let tmp = dir.join("account-page.toml.tmp");
    std::fs::write(&tmp, text)?;
    std::fs::rename(tmp, path(dir))
}

fn path(dir: &Path) -> PathBuf {
    dir.join("account-page.toml")
}

/// Whether the window is too short for the chart: `rows` is how many register rows would be in
/// view with the chart shown, `folded` whether the window has the chart folded now.
pub fn too_short(rows: f32, folded: bool) -> bool {
    if folded {
        rows < MIN_ROWS + COME_BACK
    } else {
        rows < MIN_ROWS
    }
}

/// The chart's height before it has been drawn with its read (logical pixels): the short chart
/// the account page draws (#81, `ChartView::set_compact`): its 170 px plot, its row of scheduled
/// days, its title row, legend and padding. Measured once drawn; this only keeps a page that
/// opens in a short window from showing the chart for a moment before folding it, or folding it
/// for a moment in a window where it fits.
pub fn chart_estimate() -> f32 {
    crate::charts::view::COMPACT_PLOT + 18.0 + 80.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_choice_is_remembered() {
        let dir = std::env::temp_dir().join(format!("purser-layout-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(
            load_chart_choice(&dir),
            None,
            "no choice until the person makes one"
        );
        save_chart_choice(&dir, false).unwrap();
        assert_eq!(load_chart_choice(&dir), Some(false));
        save_chart_choice(&dir, true).unwrap();
        assert_eq!(load_chart_choice(&dir), Some(true));
        std::fs::write(path(&dir), "not toml [").unwrap();
        assert_eq!(
            load_chart_choice(&dir),
            None,
            "an unreadable file is no choice"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_forecast_range_is_remembered_per_kind_of_account_beside_the_chart() {
        let dir = std::env::temp_dir().join(format!("purser-forecast-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(load_forecast_choice(&dir, true), None);
        save_chart_choice(&dir, false).unwrap();
        save_forecast_choice(&dir, true, Some(365)).unwrap();
        assert_eq!(load_forecast_choice(&dir, true), Some(Some(365)));
        assert_eq!(load_forecast_choice(&dir, false), None, "the other kind");
        save_forecast_choice(&dir, false, None).unwrap();
        assert_eq!(
            load_forecast_choice(&dir, false),
            Some(None),
            "Off is a choice"
        );
        save_chart_choice(&dir, true).unwrap();
        assert_eq!(load_chart_choice(&dir), Some(true));
        assert_eq!(load_forecast_choice(&dir, true), Some(Some(365)));
        // A range this app does not offer, or a value of another kind, is no choice, and spoils
        // no other.
        std::fs::write(
            path(&dir),
            "show_chart = false\nforecast_cash_flow = \"45\"\nforecast_other = 30\n",
        )
        .unwrap();
        assert_eq!(load_forecast_choice(&dir, true), None);
        assert_eq!(load_forecast_choice(&dir, false), None);
        assert_eq!(load_chart_choice(&dir), Some(false));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_short_window_folds_below_eight_rows_and_comes_back_above_eight_and_a_half() {
        assert!(too_short(7.9, false));
        assert!(!too_short(8.0, false));
        assert!(
            too_short(8.2, true),
            "folded, it stays folded at the threshold"
        );
        assert!(!too_short(8.5, true));
    }
}
