//! Controls that look like controls (DESIGN.md §17.4 "Controls", proposal K1).
//!
//! Four buttons and a link, on `gpui-component`'s button, coloured from the theme
//! (`appearance` gives the component its colours from Purser's tokens, so every theme source of
//! §7 draws them, contrast-checked):
//!
//! | Kind | Looks | Use it for |
//! |---|---|---|
//! | [`Kind::Main`] | filled in the accent | the page's one main action ("Add transaction") |
//! | [`Kind::Standard`] | bordered | every other button ("Account options", "Detect now") |
//! | [`Kind::Quiet`] | no border; a fill on hover, the ring on focus | toolbars and rows ("Refresh", "⋯") |
//! | [`Kind::Destructive`] | the negative colour | what deletes or ends; always behind a confirmation |
//!
//! A [`link`] is underlined in the accent and goes somewhere; a button does something. A command
//! that opens a form or a dialog ends its label in "…".
//!
//! A choice that is on looks on, and its accessible state is set by the same call that draws it:
//! [`tabs`] (cells on a line, the chosen one filled and underlined in the accent: views of one
//! list, parts of one page), [`segmented`] (a raised segment: one of two to four choices),
//! [`toggle_chip`] (a fill: on or off). In both rows a hairline stands between two neighbours
//! neither of which is chosen, so they can be counted in any font. [`state_pill`] names a state
//! in its semantic colour ("Active", "Paused", "Ended").
//!
//! Wire every press with `ui::on_press` / `.on_press(ui::pressed(cx, …))` so a screen reader's
//! click reaches a control scrolled out of view (DESIGN.md §16).
//!
//! ```ignore
//! use crate::kit::controls::{self, Kind};
//! let add = controls::command("add", "Add transaction", CommandId::AddItem, Kind::Main)
//!     .on_press(ui::pressed(cx, |this, w, cx| this.add(w, cx)));
//! let more = controls::button("row-3-more", "⋯", Kind::Quiet).accessibility_label("More actions for Rent");
//! let view = controls::tabs("views", &[(View::All, "All activity"), (View::Upcoming, "Upcoming")],
//!     self.view, controls::chosen(cx, |this, v, _, cx| this.set_view(v, cx)));
//! let only = controls::toggle_chip("needs-review", "Needs review", self.review)
//!     .on_press(ui::pressed(cx, |this, _, cx| this.toggle_review(cx)));
//! let pill = controls::state_pill("Paused", Tone::Warning, cx);
//! let link = controls::link("forecast", "View forecast").on_press(…);
//! ```

use crate::appearance::{hsla, tokens};
use crate::commands::{self, CommandId};
use crate::kit::tab_row::{TabOption, TabRow};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AccessibleAction, AnyElement, App, Div, ElementId, InteractiveElement as _, ParentElement as _,
    Role, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::tab::{Tab, TabBar};
use gpui_component::{ActiveTheme as _, Selectable as _, Sizable as _, Size};
use std::rc::Rc;

/// The main button's fill under the pointer (`step` 0.12) or pressed (0.2): the accent moved
/// away from its label's colour, so the label's contrast only grows (`appearance` installs it).
pub fn main_hover(t: &crate::theme::Tokens, step: f64) -> crate::theme::Rgb {
    use crate::theme::Rgb;
    let away = if t.on_accent.luminance() > 0.5 {
        Rgb::new(0, 0, 0)
    } else {
        Rgb::new(255, 255, 255)
    };
    t.accent.mix(away, step)
}

/// Which of the four buttons.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// The page's main action: one per page, filled in the accent.
    Main,
    /// A bordered button: the default.
    Standard,
    /// A toolbar or row button: no border, a fill on hover.
    Quiet,
    /// Deletes, voids or ends: the negative colour, always behind a confirmation.
    Destructive,
}

/// Give an existing `gpui-component` button one of the four looks.
pub fn styled(b: Button, kind: Kind) -> Button {
    match kind {
        Kind::Main => b.primary(),
        // gpui-component's default variant: the button colour with the input border.
        Kind::Standard => b,
        Kind::Quiet => b.ghost(),
        Kind::Destructive => b.danger(),
    }
}

/// A button whose visible label is its accessible name. Its id is also its pointer path in the
/// in-process tests (`debug_bounds(id)`).
pub fn button(id: impl Into<SharedString>, label: impl Into<SharedString>, kind: Kind) -> Button {
    let id: SharedString = id.into();
    let label: SharedString = label.into();
    let selector = id.to_string();
    styled(
        Button::new(ElementId::Name(id.clone()))
            .label(label.clone())
            .debug_selector(move || selector.clone())
            .accessibility_id(id)
            .accessibility_label(label)
            .with_size(Size::Small),
        kind,
    )
}

/// A button for a registry command: its accessible name adds the key ("Add transaction, n"),
/// its tooltip shows it, so the key is heard and seen.
pub fn command(id: impl Into<SharedString>, label: &str, command: CommandId, kind: Kind) -> Button {
    let keys = commands::display_keys(commands::spec(command).keys);
    let name = if keys.is_empty() {
        label.to_string()
    } else {
        format!("{label}, {keys}")
    };
    let b = button(id, label.to_string(), kind).accessibility_label(name);
    if keys.is_empty() {
        b
    } else {
        b.tooltip(format!("{label} ({keys})"))
    }
}

/// A quiet button for a registry command whose face is an icon: `words` are its accessible name
/// and its tooltip, each with the key.
pub fn icon_command(
    id: impl Into<SharedString>,
    words: &str,
    icon: gpui_component::Icon,
    command: CommandId,
) -> Button {
    let id: SharedString = id.into();
    let selector = id.to_string();
    let keys = commands::display_keys(commands::spec(command).keys);
    Button::new(ElementId::Name(id.clone()))
        .icon(icon)
        .debug_selector(move || selector.clone())
        .accessibility_id(id)
        .accessibility_label(format!("{words}, {keys}"))
        .tooltip(format!("{words} ({keys})"))
        .ghost()
}

/// A link: underlined in the accent, announced as a link, and it goes somewhere.
pub fn link(id: impl Into<SharedString>, label: impl Into<SharedString>) -> Button {
    let id: SharedString = id.into();
    let label: SharedString = label.into();
    let selector = id.to_string();
    Button::new(ElementId::Name(id.clone()))
        .label(label.clone())
        .debug_selector(move || selector.clone())
        .accessibility_id(id)
        .accessibility_label(label)
        .role(Role::Link)
        .link()
        .with_size(Size::Small)
}

/// What a choice control does when one of its options is chosen.
pub type OnChoose<T> = Rc<dyn Fn(T, &mut Window, &mut App)>;

/// A choice handler that runs `f` on the view `cx` belongs to (as `ui::pressed` does for a press).
pub fn chosen<T: 'static, V: 'static>(
    cx: &gpui::Context<T>,
    f: impl Fn(&mut T, V, &mut Window, &mut gpui::Context<T>) + 'static,
) -> OnChoose<V> {
    let this = cx.entity().downgrade();
    Rc::new(move |v, window, cx| {
        this.update(cx, |this, cx| f(this, v, window, cx)).ok();
    })
}

fn tab_row<T: Copy + PartialEq + 'static>(
    id: &str,
    options: &[(T, &str)],
    hints: &[&'static str],
    selected: T,
    on_choose: OnChoose<T>,
) -> TabRow {
    let chosen = options.iter().position(|(v, _)| *v == selected);
    let options = options
        .iter()
        .enumerate()
        .map(|(ix, (value, label))| {
            let (value, f) = (*value, on_choose.clone());
            TabOption {
                label: SharedString::from(label.to_string()),
                hint: hints.get(ix).copied(),
                choose: Rc::new(move |w, cx| f(value, w, cx)),
            }
        })
        .collect();
    TabRow::new(id, options, chosen)
}

/// Tabs: views of one list or parts of one page, as cells on a line across the page. The chosen
/// one is filled faintly in the accent with the accent's line under it, and is the selected tab
/// to assistive technology; ← and → move between tabs, Enter and Space choose. Tabs that do not
/// fit are never cut: "2 more ▾" lists them (`kit::tab_row`). Each tab's pointer path is
/// `"{id}-{index}"` for the in-process tests; the button's is `"{id}-more"`.
pub fn tabs<T: Copy + PartialEq + 'static>(
    id: &str,
    options: &[(T, &str)],
    selected: T,
    on_choose: OnChoose<T>,
) -> TabRow {
    tab_row(id, options, &[], selected, on_choose)
}

/// [`tabs`] whose tabs each explain themselves on hover and keyboard focus (`hints`, one per
/// option in order; the register's views).
pub fn hinted_tabs<T: Copy + PartialEq + 'static>(
    id: &str,
    options: &[(T, &str)],
    hints: &[&'static str],
    selected: T,
    on_choose: OnChoose<T>,
) -> TabRow {
    tab_row(id, options, hints, selected, on_choose)
}

/// The hairline between two segments neither of which is chosen.
#[derive(gpui::IntoElement)]
struct SegmentLine;

impl gpui::RenderOnce for SegmentLine {
    fn render(self, _: &mut Window, cx: &mut App) -> impl gpui::IntoElement {
        div()
            .flex_shrink_0()
            .w(px(1.0))
            .h(px(12.0))
            .bg(hsla(tokens(cx).text_secondary).opacity(0.45))
    }
}

/// A segmented control: one of two to four choices that fit ("All", "Pending", "Posted"). The
/// chosen segment is raised, a hairline stands between two that are not; the chosen one is the
/// selected tab to assistive technology.
pub fn segmented<T: Copy + PartialEq + 'static>(
    id: &str,
    options: &[(T, &str)],
    selected: T,
    on_choose: OnChoose<T>,
) -> TabBar {
    let index = options.iter().position(|(v, _)| *v == selected);
    let mut bar = TabBar::new(SharedString::from(id.to_string()));
    if let Some(ix) = index {
        bar = bar.selected_index(ix);
    }
    for (ix, (value, label)) in options.iter().enumerate() {
        let (value, label) = (*value, SharedString::from(label.to_string()));
        let click = on_choose.clone();
        let a11y = on_choose.clone();
        let name = format!("{id}-{ix}");
        let line = ix + 1 < options.len() && index != Some(ix) && index != Some(ix + 1);
        bar = bar.child(
            Tab::new()
                .label(label.clone())
                .aria_label(label)
                .selected(index == Some(ix))
                .debug_selector(move || name.clone())
                .on_click(move |_, w, cx| click(value, w, cx))
                // A screen reader's press reaches a segment scrolled out of view (DESIGN.md §16).
                .on_a11y_action(AccessibleAction::Click, move |_, w, cx| a11y(value, w, cx))
                .when(line, |tab| {
                    // At the segment's trailing edge, on the centre of its 18 px of words.
                    tab.child(div().absolute().right_0().top(px(3.0)).child(SegmentLine))
                }),
        );
    }
    bar.segmented().with_size(Size::Small)
}

/// One segment of a segmented control built from buttons (a form's radio group, a chart's
/// ranges), drawn as [`segmented`] draws its tabs: quiet, and raised on the tray while it is
/// chosen. Its accessible state is the drawn one. The caller adds the press and an accessible
/// name that says more than the short words ("History past 3 months" for "3M").
pub fn segment(
    id: impl Into<SharedString>,
    words: impl Into<SharedString>,
    on: bool,
    cx: &App,
) -> Button {
    let t = tokens(cx);
    let b = button(id, words, Kind::Quiet).selected(on).toggled(on);
    if on {
        b.bg(cx.theme().background)
            .text_color(hsla(t.text))
            .shadow_sm()
    } else {
        b.text_color(hsla(t.text_secondary))
    }
}

/// The tray the [`segment`]s of one choice stand on: `(chosen, segment)` in order, with
/// [`segmented`]'s hairline between two that are not chosen.
pub fn segment_tray(segments: Vec<(bool, AnyElement)>, cx: &App) -> Div {
    let mut tray = div()
        .flex()
        .flex_shrink_0()
        .items_center()
        .p_0p5()
        .rounded_md()
        .bg(cx.theme().tab_bar_segmented);
    let mut before = None;
    for (on, segment) in segments {
        if before == Some(false) && !on {
            tray = tray.child(SegmentLine);
        } else if before.is_some() {
            // The same room, so choosing a segment moves nothing.
            tray = tray.child(div().flex_shrink_0().w(px(1.0)));
        }
        tray = tray.child(segment);
        before = Some(on);
    }
    tray
}

/// A toggle chip: on or off ("Needs review", "Show voided"). On is filled; to assistive
/// technology it is a toggle button, pressed when on. The caller adds the press.
pub fn toggle_chip(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    on: bool,
) -> Button {
    button(id, label, Kind::Standard)
        .rounded(gpui_component::button::ButtonRounded::Large)
        .selected(on)
        .toggled(on)
}

/// What a state means, for its colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    /// Active, on track, current.
    Positive,
    /// Paused, pending, due soon.
    Warning,
    /// Late, over, failed.
    Negative,
    /// Ended, closed, hidden.
    Neutral,
}

impl Tone {
    /// The tone of a state the server names in code (schedules, budgets, connections).
    pub fn of(code: &str) -> Tone {
        match code {
            "active" | "on_track" | "ok" | "current" | "healthy" | "vested" => Tone::Positive,
            "paused" | "pending" | "due" | "due_soon" | "warning" | "stale" | "near" => {
                Tone::Warning
            }
            "late" | "over" | "over_budget" | "failed" | "error" | "overdue" => Tone::Negative,
            _ => Tone::Neutral,
        }
    }
}

/// A small pill that names a state in its colour: "Active", "Paused", "Ended". Not a control:
/// its words are its accessible text. Pass words, never the server's code (`kit::values`).
pub fn state_pill(label: impl Into<SharedString>, tone: Tone, cx: &App) -> Div {
    let t = tokens(cx);
    let colour = match tone {
        Tone::Positive => t.positive,
        Tone::Warning => t.warning,
        Tone::Negative => t.negative,
        Tone::Neutral => t.text_secondary,
    };
    div()
        .flex_shrink_0()
        .px_2()
        .rounded_full()
        .bg(hsla(colour).opacity(0.12))
        .text_color(hsla(colour))
        .text_xs()
        .font_weight(gpui::FontWeight::MEDIUM)
        .whitespace_nowrap()
        .child(label.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every theme source of DESIGN.md §7: the main button's label stays readable at rest, under
    /// the pointer and pressed; the destructive label on its tint keeps the text contrast.
    #[test]
    fn button_colours_keep_contrast_on_every_theme_source() {
        use crate::theme::{self, Rgb, contrast};
        let omarchy = r##"
            accent = "#7aa2f7"
            background = "#1a1b26"
            dark_background = "#16161e"
            darker_background = "#101014"
            lighter_background = "#24283b"
            selection = "#33467c"
            bright_foreground = "#c0caf5"
            foreground = "#a9b1d6"
            muted = "#414868"
            green = "#9ece6a"
            red = "#f7768e"
            yellow = "#e0af68"
            bright_magenta = "#bb9af7"
        "##;
        let mut themes = vec![
            theme::from_fallback(false),
            theme::from_fallback(true),
            theme::from_omarchy(omarchy, "tokyo-night").unwrap(),
        ];
        for accent in [
            Rgb::new(0x35, 0x84, 0xe4),
            Rgb::new(0xf5, 0xc2, 0x11),
            Rgb::new(0xe0, 0x1b, 0x24),
            Rgb::new(0x98, 0x41, 0xbb),
        ] {
            themes.push(theme::from_portal(false, Some(accent)));
            themes.push(theme::from_portal(true, Some(accent)));
        }
        for th in themes {
            let t = th.tokens;
            for step in [0.0, 0.12, 0.2] {
                let fill = main_hover(&t, step);
                assert!(
                    contrast(t.on_accent, fill) >= 4.5,
                    "{}: main label at {step}",
                    th.source
                );
            }
            let rest = t.raised.mix(t.negative, 0.1);
            assert!(
                contrast(t.negative, rest) >= 4.0,
                "{}: destructive label on its tint",
                th.source
            );
            // The destructive tint: 26% of the negative colour over the raised surface.
            let tint = t.raised.mix(t.negative, 0.26);
            assert!(
                contrast(t.negative, tint) >= 3.0,
                "{}: destructive label on its pressed tint",
                th.source
            );
        }
    }

    #[test]
    fn tones_of_server_states() {
        assert_eq!(Tone::of("active"), Tone::Positive);
        assert_eq!(Tone::of("paused"), Tone::Warning);
        assert_eq!(Tone::of("late"), Tone::Negative);
        assert_eq!(Tone::of("ended"), Tone::Neutral);
        assert_eq!(Tone::of("something_new"), Tone::Neutral);
    }
}
