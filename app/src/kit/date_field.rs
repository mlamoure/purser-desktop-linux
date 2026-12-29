//! The date field (DESIGN.md §17.3, §17.4 "Forms"; issue #81, L78): every date a person enters
//! or filters by. It shows the date in words ("Dec 24, 2026"), takes typing in the forms people
//! write a date in (`2026-12-24`, `12/24`, `12/24/26`, `Dec 24`, `24 Dec 2026`, `t` or `today`),
//! steps a day with `+` and `-` while the field holds a whole date, `t` jumps to today, and its
//! calendar button opens `gpui-component`'s calendar under the field. The value is the server's
//! `YYYY-MM-DD` (or none); what the person sees is always words.
//!
//! The typed text is read when the field loses the focus or the person presses Enter (Enter
//! then moves on, §17.4), so a half-typed "12/2" never filters a register. A form reads
//! [`DateField::current`] at save, which parses what is typed right now.
//!
//! ```ignore
//! // In a form's constructor (a view `T` that owns the field):
//! let date = cx.new(|cx| DateField::new("Date", Some(today.clone()), &today, window, cx));
//! cx.subscribe(&date, |this, _, DateFieldEvent::Changed(day), cx| {
//!     this.draft.date = day.clone().unwrap_or_default();
//!     cx.notify();
//! })
//! .detach();
//! // In render, inside the sheet's body:
//! kit::field::Field::new("add-date", "Date").child(date.clone())
//! ```
//!
//! Min and max (the web's `<input type="date" min max>`) are [`DateField::bounds`]: a typed date
//! outside them is refused with a sentence and the calendar greys out the days beyond them.

use crate::appearance::{hsla, tokens};
use crate::bills::dates;
use gpui::{
    App, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement, KeyDownEvent, Render,
    Role, SharedString, Window, div, prelude::*,
};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::calendar::{Calendar, CalendarEvent, CalendarState, Date, Matcher};
use gpui_component::input::{Input, InputEvent, InputState};
use gpui_component::popover::Popover;
use gpui_component::{IconName, Sizable as _};

/// What the field tells the form: the day chosen (`YYYY-MM-DD`), or none (the field emptied).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DateFieldEvent {
    Changed(Option<String>),
}

/// The sentence under a field whose text is not a date.
pub const NOT_A_DATE: &str = "Type a date such as Dec 24, 2026, 12/24 or 2026-12-24.";

/// The help line forms show under a date field (the drawing's words).
pub const KEYS_HELP: &str = "Type a date, or t for today, + and − to step a day.";

const MONTHS: [&str; 12] = [
    "january",
    "february",
    "march",
    "april",
    "may",
    "june",
    "july",
    "august",
    "september",
    "october",
    "november",
    "december",
];

fn days_in_month(y: i64, m: u32) -> u32 {
    match m {
        2 if (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

fn iso(y: i64, m: u32, d: u32) -> Option<String> {
    ((1..=12).contains(&m) && d >= 1 && d <= days_in_month(y, m) && (1..=9999).contains(&y))
        .then(|| format!("{y:04}-{m:02}-{d:02}"))
}

/// A month's number from its name or a prefix of three letters or more ("Dec", "sept").
fn month(word: &str) -> Option<u32> {
    let w = word.trim_end_matches('.').to_lowercase();
    if w.len() < 3 {
        return None;
    }
    MONTHS
        .iter()
        .position(|m| m.starts_with(&w))
        .map(|i| i as u32 + 1)
}

/// A year as typed: four digits, or two (20xx).
fn year(s: &str) -> Option<i64> {
    match s.len() {
        4 => s.parse().ok(),
        2 => s.parse::<i64>().ok().map(|y| 2000 + y),
        _ => None,
    }
}

/// What the person typed, as `YYYY-MM-DD`. `reference` is the field's current day (else today):
/// a date typed without a year takes its year, `t` and `today` are `today`. `None` when the text
/// is not a date (empty text included; the caller decides whether a field may be empty).
///
/// Numbers are month first (`12/24`, the app's language, en-US); a first number over 12 that
/// cannot be a month reads day first (`24/12`).
pub fn parse(text: &str, reference: &str, today: &str) -> Option<String> {
    let s = text.trim();
    if s.is_empty() {
        return None;
    }
    let lower = s.to_lowercase();
    if lower == "t" || lower == "today" {
        return dates::is_day(today).then(|| today.to_string());
    }
    let ref_year: i64 = reference
        .get(..4)
        .and_then(|y| y.parse().ok())
        .or_else(|| today.get(..4).and_then(|y| y.parse().ok()))?;
    // 2026-12-24 or 2026/12/24.
    let nums: Vec<&str> = s.split(['-', '/', '.']).collect();
    if nums
        .iter()
        .all(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
    {
        let n = |i: usize| nums[i].parse::<u32>().ok();
        return match nums.len() {
            3 if nums[0].len() == 4 => iso(nums[0].parse().ok()?, n(1)?, n(2)?),
            2 | 3 => {
                let y = if nums.len() == 3 {
                    year(nums[2])?
                } else {
                    ref_year
                };
                let (a, b) = (n(0)?, n(1)?);
                iso(y, a, b).or_else(|| (a > 12).then(|| iso(y, b, a)).flatten())
            }
            _ => None,
        };
    }
    // Dec 24, Dec 24 2026, December 24, 2026, 24 Dec, 24 Dec 2026.
    let words: Vec<&str> = s
        .split(|c: char| c.is_whitespace() || c == ',')
        .filter(|w| !w.is_empty())
        .collect();
    let (m, d, y) = match words.as_slice() {
        [m, d] if month(m).is_some() => (month(m)?, *d, None),
        [d, m] if month(m).is_some() => (month(m)?, *d, None),
        [m, d, y] if month(m).is_some() => (month(m)?, *d, Some(*y)),
        [d, m, y] if month(m).is_some() => (month(m)?, *d, Some(*y)),
        _ => return None,
    };
    let d: u32 = d
        .trim_end_matches(|c: char| c.is_ascii_alphabetic())
        .parse()
        .ok()?;
    let y = match y {
        Some(y) => year(y)?,
        None => ref_year,
    };
    iso(y, m, d)
}

/// `day` moved by `by` days.
pub fn step(day: &str, by: i64) -> Option<String> {
    dates::parse(day).map(|d| dates::iso(d + by))
}

/// The date in words, as every value is written (§17.4 Values): "Dec 24, 2026".
pub fn words(day: &str) -> String {
    dates::format_date(Some(day))
}

/// Whether `day` lies within `min`..=`max` (both `YYYY-MM-DD`, either open), and if not, the
/// sentence that says so.
pub fn out_of_bounds(day: &str, min: Option<&str>, max: Option<&str>) -> Option<String> {
    match (min, max) {
        (Some(lo), _) if day < lo => Some(format!("Choose a date on or after {}.", words(lo))),
        (_, Some(hi)) if day > hi => Some(format!("Choose a date on or before {}.", words(hi))),
        _ => None,
    }
}

fn civil(day: &str) -> Option<jiff::civil::Date> {
    let d = dates::parse(day)?;
    let (y, m, dd) = dates::civil(d);
    jiff::civil::Date::new(y as i16, m as i8, dd as i8).ok()
}

/// A date entry with its calendar. See the module's doc comment.
pub struct DateField {
    label: SharedString,
    input: Entity<InputState>,
    calendar: Entity<CalendarState>,
    value: Option<String>,
    today: String,
    min: Option<String>,
    max: Option<String>,
    /// The sentence for a day after `max`, where the form has its own.
    late: Option<SharedString>,
    open: bool,
    error: Option<String>,
}

impl EventEmitter<DateFieldEvent> for DateField {}

impl DateField {
    /// `label` is the field's accessible name ("Date", "Start date"); `value` its day or none;
    /// `today` the ledger's day (`t` and the calendar's today).
    pub fn new(
        label: impl Into<SharedString>,
        value: Option<String>,
        today: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let value = value.filter(|v| dates::is_day(v));
        let shown = value.as_deref().map(words).unwrap_or_default();
        let input = cx.new(|cx| {
            let mut s = InputState::new(window, cx).placeholder("Dec 24, 2026");
            s.set_value(shown, window, cx);
            s
        });
        cx.subscribe_in(&input, window, |this, _, ev: &InputEvent, w, cx| match ev {
            InputEvent::Blur | InputEvent::PressEnter { .. } => this.commit(w, cx),
            InputEvent::Focus => this.input.update(cx, |s, cx| s.select_all(w, cx)),
            InputEvent::Change => {}
        })
        .detach();
        let calendar = cx.new(|cx| CalendarState::new(window, cx));
        cx.subscribe_in(&calendar, window, |this, _, ev: &CalendarEvent, w, cx| {
            let CalendarEvent::Selected(Date::Single(Some(d))) = ev else {
                return;
            };
            let day = format!("{:04}-{:02}-{:02}", d.year(), d.month(), d.day());
            this.open = false;
            this.set(Some(day), w, cx);
            this.input.update(cx, |s, cx| s.focus(w, cx));
        })
        .detach();
        let mut this = DateField {
            label: label.into(),
            input,
            calendar,
            value,
            today: today.to_string(),
            min: None,
            max: None,
            late: None,
            open: false,
            error: None,
        };
        this.sync_calendar(window, cx);
        this
    }

    /// The earliest and latest day the field takes (`YYYY-MM-DD`), as the web's `min` / `max`.
    pub fn bounds(
        &mut self,
        min: Option<String>,
        max: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.min = min;
        self.max = max;
        let (lo, hi) = (
            self.min.as_deref().and_then(civil),
            self.max.as_deref().and_then(civil),
        );
        self.calendar.update(cx, |c, cx| {
            c.set_disabled_matcher(
                Matcher::custom(move |d: &jiff::civil::Date| {
                    lo.is_some_and(|lo| *d < lo) || hi.is_some_and(|hi| *d > hi)
                }),
                window,
                cx,
            )
        });
    }

    /// What the field says of a day after its latest one, in place of "Choose a date on or
    /// before …": a form whose web page has its own sentence.
    pub fn late_words(&mut self, words: impl Into<SharedString>) {
        self.late = Some(words.into());
    }

    /// The words the empty field shows: an example for a form's date (the default, "Dec 24,
    /// 2026"), what an empty filter means for a filter ("Start date", "Any date").
    pub fn placeholder(&mut self, words: &str, window: &mut Window, cx: &mut Context<Self>) {
        let words = words.to_string();
        self.input
            .update(cx, |s, cx| s.set_placeholder(words, window, cx));
    }

    /// The committed day.
    pub fn value(&self) -> Option<&str> {
        self.value.as_deref()
    }

    /// What is typed right now, read as a day: `Ok(None)` for an empty field, `Err` with the
    /// sentence to show for text that is not a date or lies outside the bounds. A form calls it
    /// at save, so text typed without leaving the field counts.
    pub fn current(&self, cx: &App) -> Result<Option<String>, String> {
        let text = self.input.read(cx).value().to_string();
        if text.trim().is_empty() {
            return Ok(None);
        }
        let reference = self.value.as_deref().unwrap_or(&self.today);
        let day = parse(&text, reference, &self.today).ok_or_else(|| NOT_A_DATE.to_string())?;
        match out_of_bounds(&day, self.min.as_deref(), self.max.as_deref()) {
            Some(e) => Err(match &self.late {
                Some(late) if self.max.as_deref().is_some_and(|hi| day.as_str() > hi) => {
                    late.to_string()
                }
                _ => e,
            }),
            None => Ok(Some(day)),
        }
    }

    /// The sentence under the field when its text is not a date (the field's own check).
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// Set the day from outside (a chart day, a filter cleared), without telling the form.
    pub fn set_quietly(
        &mut self,
        day: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.value = day.filter(|d| dates::is_day(d));
        self.error = None;
        let shown = self.value.as_deref().map(words).unwrap_or_default();
        self.input
            .update(cx, |s, cx| s.set_value(shown, window, cx));
        self.sync_calendar(window, cx);
        cx.notify();
    }

    /// Put the keyboard focus in the field.
    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        self.input.update(cx, |s, cx| s.focus(window, cx));
    }

    fn set(&mut self, day: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let changed = day != self.value;
        self.set_quietly(day, window, cx);
        if changed {
            cx.emit(DateFieldEvent::Changed(self.value.clone()));
        }
    }

    /// Read the typed text: a date shows in words and becomes the value; anything else keeps the
    /// text and says why under it.
    fn commit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.current(cx) {
            Ok(day) => self.set(day, window, cx),
            Err(e) => {
                self.error = Some(e);
                cx.notify();
            }
        }
    }

    fn sync_calendar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let day = self
            .value
            .as_deref()
            .or(Some(self.today.as_str()))
            .and_then(civil);
        self.calendar
            .update(cx, |c, cx| c.set_date(Date::Single(day), window, cx));
    }

    /// `t`, `+` and `-` while the field holds a whole date (or is empty, for `t`); any other key,
    /// and these while a date is half typed ("Oct" has a `t`), type as usual.
    fn key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let m = ev.keystroke.modifiers;
        if m.control || m.alt || m.platform || m.function {
            return;
        }
        let Some(ch) = ev.keystroke.key_char.as_deref() else {
            return;
        };
        let text = self.input.read(cx).value().to_string();
        let whole = self.current(cx).ok().flatten();
        let next = match (ch, whole) {
            ("t" | "T", Some(_)) => Some(self.today.clone()),
            ("t" | "T", None) if text.trim().is_empty() => Some(self.today.clone()),
            ("+" | "=", Some(d)) => step(&d, 1),
            ("-", Some(d)) => step(&d, -1),
            _ => None,
        };
        let Some(day) = next else { return };
        cx.stop_propagation();
        if out_of_bounds(&day, self.min.as_deref(), self.max.as_deref()).is_some() {
            return;
        }
        self.set(Some(day), window, cx);
        self.input.update(cx, |s, cx| s.select_all(window, cx));
    }
}

impl Focusable for DateField {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.input.read(cx).focus_handle(cx)
    }
}

impl Render for DateField {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = tokens(cx);
        let calendar = self.calendar.clone();
        let calendar_focus = self.calendar.read(cx).focus_handle.clone();
        let label = self.label.clone();
        let spoken = match &self.value {
            Some(d) => format!("{label}, {}", words(d)),
            None => label.to_string(),
        };
        let open = self.open;
        let this = cx.entity().downgrade();
        div()
            .id(SharedString::from(format!("date-field-{}", self.label)))
            .role(Role::Group)
            .aria_label(label.clone())
            .capture_key_down(cx.listener(|this, ev: &KeyDownEvent, w, cx| this.key(ev, w, cx)))
            .w_full()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(Input::new(&self.input).aria_label(spoken)),
                    )
                    .child(
                        Popover::new(SharedString::from(format!("date-calendar-{label}")))
                            .open(open)
                            .on_open_change(move |open, _, cx| {
                                this.update(cx, |this, cx| {
                                    this.open = *open;
                                    cx.notify();
                                })
                                .ok();
                            })
                            .track_focus(&calendar_focus)
                            .trigger(
                                Button::new(SharedString::from(format!("date-open-{label}")))
                                    .icon(IconName::Calendar)
                                    .ghost()
                                    .small()
                                    .accessibility_label(format!("Choose {label} from a calendar"))
                                    .tooltip("Calendar"),
                            )
                            .content(move |_, _, _| Calendar::new(&calendar)),
                    ),
            )
            .when_some(self.error.clone(), |d, e| {
                d.child(
                    div()
                        .id("date-field-error")
                        .role(Role::Alert)
                        .aria_label(e.clone())
                        .text_xs()
                        .text_color(hsla(t.negative))
                        .child(e),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TODAY: &str = "2026-12-24";

    fn p(s: &str) -> Option<String> {
        parse(s, TODAY, TODAY)
    }

    #[test]
    fn typed_forms_read_as_days() {
        for (typed, day) in [
            ("2026-12-24", "2026-12-24"),
            ("2027/01/05", "2027-01-05"),
            ("12/24", "2026-12-24"),
            ("1/5", "2026-01-05"),
            ("12/24/26", "2026-12-24"),
            ("12/24/2027", "2027-12-24"),
            ("24/12", "2026-12-24"),
            ("Dec 24", "2026-12-24"),
            ("dec 24", "2026-12-24"),
            ("December 24, 2026", "2026-12-24"),
            ("Sept 3 2025", "2025-09-03"),
            ("24 Dec", "2026-12-24"),
            ("24 Dec 2026", "2026-12-24"),
            ("Mar 1st", "2026-03-01"),
            ("Feb 29 2028", "2028-02-29"),
            ("t", TODAY),
            ("Today", TODAY),
            ("  12/24  ", "2026-12-24"),
        ] {
            assert_eq!(p(typed).as_deref(), Some(day), "{typed:?}");
        }
    }

    #[test]
    fn what_is_not_a_day_is_refused() {
        for typed in [
            "",
            "Oc",
            "Oct",
            "13/13",
            "2/30",
            "Feb 29 2027",
            "2026-13-01",
            "12",
            "ju 4",
            "yesterday",
            "12/24/2026/1",
            "2026-12-24x",
        ] {
            assert_eq!(p(typed), None, "{typed:?}");
        }
    }

    #[test]
    fn a_day_without_a_year_takes_the_fields_year() {
        assert_eq!(
            parse("Mar 3", "2024-06-01", TODAY).as_deref(),
            Some("2024-03-03")
        );
        assert_eq!(parse("3/3", "", TODAY).as_deref(), Some("2026-03-03"));
    }

    #[test]
    fn steps_cross_months_and_years() {
        assert_eq!(step("2026-12-31", 1).as_deref(), Some("2027-01-01"));
        assert_eq!(step("2028-03-01", -1).as_deref(), Some("2028-02-29"));
        assert_eq!(step("nope", 1), None);
    }

    #[test]
    fn bounds_name_the_limit_in_words() {
        assert_eq!(
            out_of_bounds("2026-12-25", None, Some(TODAY)).as_deref(),
            Some("Choose a date on or before Dec 24, 2026.")
        );
        assert_eq!(
            out_of_bounds("2026-11-30", Some("2026-12-01"), None).as_deref(),
            Some("Choose a date on or after Dec 1, 2026.")
        );
        assert_eq!(out_of_bounds(TODAY, Some(TODAY), Some(TODAY)), None);
        assert_eq!(words(TODAY), "Dec 24, 2026");
    }
}
