//! The row `kit::controls::tabs` draws: cells on a line (DESIGN.md §17.4 "Controls", L115).
//!
//! `gpui-component`'s tab bar cannot draw it (its gaps, corners and chosen fill are fixed), so
//! the row stands on the layer below it, `gpui-base`'s unstyled tabs, which own what a tab list
//! is: one Tab stop, ← → Home and End between the tabs, Enter and Space to choose, the roles
//! and the chosen state. This module adds the look and what happens when the tabs do not fit.
//!
//! **Tabs that do not fit.** A tab is never cut: the row shows as many whole tabs as there is
//! room for, always with the chosen one (or the one the keyboard is on), and "2 more ▾" at its
//! end says how many are not shown and lists them. The tabs that are not shown stay in the list,
//! out of view, so the arrow keys and a screen reader still reach every one.

use super::menu::{At, Item, Menu};
use crate::appearance::{hsla, tokens};
use crate::kit::controls::{self, Kind};
use crate::theme::{Rgb, Tokens, contrast};
use crate::ui::PressExt as _;
use gpui::{
    AccessibleAction, AnyElement, App, Bounds, Context, FocusHandle, FontWeight, IntoElement,
    ParentElement as _, Pixels, RenderOnce, SharedString, TextRun, Window, div, prelude::*, px,
    rems,
};
use gpui_base::{Tab, Tabs};
use gpui_component::{ElementExt as _, Selectable as _};
use std::cell::Cell;
use std::ops::Range;
use std::rc::Rc;

type Choose = Rc<dyn Fn(&mut Window, &mut App)>;

/// One tab: its words, its hint (hover and keyboard focus) and what choosing it does.
pub(super) struct TabOption {
    pub label: SharedString,
    pub hint: Option<&'static str>,
    pub choose: Choose,
}

/// A row of tabs, made by `controls::tabs` and `controls::hinted_tabs`.
#[derive(IntoElement)]
pub struct TabRow {
    id: SharedString,
    options: Vec<TabOption>,
    chosen: Option<usize>,
    end: Option<AnyElement>,
}

impl TabRow {
    pub(super) fn new(id: &str, options: Vec<TabOption>, chosen: Option<usize>) -> Self {
        TabRow {
            id: SharedString::from(id.to_string()),
            options,
            chosen,
            end: None,
        }
    }

    /// A control at the row's end, on the tabs' line ("Show chart").
    pub fn end(mut self, end: impl IntoElement) -> Self {
        self.end = Some(end.into_any_element());
        self
    }
}

/// What the row keeps between frames.
struct State {
    /// The room for the tabs as last laid out; `None` before the first frame.
    room: Option<Pixels>,
    /// Around each tab, to know which one the keyboard is on (the tab's own handle is
    /// `gpui-base`'s).
    around: Vec<FocusHandle>,
    menu: Option<Menu<usize>>,
    /// The button that opened the menu: the focus goes back to it.
    button: FocusHandle,
    /// Where "2 more ▾" was drawn, for its menu.
    more: Rc<Cell<Bounds<Pixels>>>,
}

const SIDE: f32 = 12.0;
const LINE: Pixels = px(1.0);
const ACCENT_LINE: Pixels = px(2.0);
const HAIRLINE: Pixels = px(14.0);
/// Words (0.875rem) with 4 px above and below, and the accent line.
const HEIGHT: gpui::Rems = rems(2.0);
const TEXT: gpui::Rems = rems(0.875);

/// The chosen tab's fill: this much of the accent over the page, less where a theme's text would
/// lose its contrast on it.
const FILL: f64 = 0.16;

pub(super) fn chosen_fill(t: &Tokens) -> f64 {
    let readable = |fill: f64| {
        let on = |ground: Rgb| contrast(t.text, ground.mix(t.accent, fill)) >= 4.5;
        on(t.surface) && on(t.raised)
    };
    [FILL, 0.12, 0.08, 0.04]
        .into_iter()
        .find(|&f| readable(f))
        .unwrap_or(0.0)
}

/// The tabs shown in `room`: whole ones, with `keep` among them, from the first tab on where
/// `keep` still fits, one line's width between neighbours.
fn shown(widths: &[Pixels], room: Pixels, keep: usize) -> Range<usize> {
    let Some(&kept) = widths.get(keep) else {
        return 0..widths.len();
    };
    let (mut first, mut end, mut used) = (keep, keep + 1, kept);
    while first > 0 && used + LINE + widths[first - 1] <= room {
        first -= 1;
        used += LINE + widths[first];
    }
    while end < widths.len() && used + LINE + widths[end] <= room {
        used += LINE + widths[end];
        end += 1;
    }
    first..end
}

/// The width of some tabs with the lines between them.
fn span(widths: &[Pixels]) -> Pixels {
    let lines = LINE * widths.len().saturating_sub(1) as f32;
    widths.iter().fold(lines, |sum, w| sum + *w)
}

/// The tabs' widths and the ones shown in `room` (`None`: not measured yet, so all of them),
/// with "N more" (`more` wide) after them where some are not. In a row narrower than the one tab
/// it must show, that tab's words end in an ellipsis.
fn fold(
    words: &[Pixels],
    more: Pixels,
    room: Option<Pixels>,
    keep: usize,
) -> (Vec<Pixels>, Range<usize>) {
    match room {
        Some(room) if span(words) > room => {
            let room = (room - LINE - more).max(px(0.0));
            let widths: Vec<Pixels> = words.iter().map(|w| (*w).min(room)).collect();
            let view = shown(&widths, room, keep);
            (widths, view)
        }
        _ => (words.to_vec(), 0..words.len()),
    }
}

/// The width of `words` in the row's font, the chosen tab's weight counted, so choosing a tab
/// never moves its neighbours.
fn width(words: &SharedString, window: &Window) -> Pixels {
    let size = TEXT.to_pixels(window.rem_size());
    let style = window.text_style();
    let widest = [style.font_weight, FontWeight::SEMIBOLD]
        .into_iter()
        .map(|weight| {
            let run = TextRun {
                len: words.len(),
                font: gpui::Font {
                    weight,
                    ..style.font()
                },
                color: gpui::Hsla::default(),
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            window
                .text_system()
                .shape_line(words.clone(), size, &[run], None)
                .width
        })
        .fold(px(0.0), Pixels::max);
    px(f32::from(widest).ceil() + 2.0 * SIDE)
}

/// The hairline between two neighbours, centred on the words; `quiet` keeps its width only.
fn between(drawn: bool, cx: &App) -> gpui::Div {
    div()
        .flex()
        .flex_shrink_0()
        .items_center()
        .h(HEIGHT)
        .pb(ACCENT_LINE)
        .child(
            div()
                .w(LINE)
                .h(HAIRLINE)
                .when(drawn, |d| d.bg(hsla(tokens(cx).border))),
        )
}

impl RenderOnce for TabRow {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let TabRow {
            id,
            options,
            chosen,
            end,
        } = self;
        let t = tokens(cx);
        let n = options.len();
        let state =
            window.use_keyed_state(SharedString::from(format!("{id}-row")), cx, |_, cx| State {
                room: None,
                around: vec![],
                menu: None,
                button: cx.focus_handle().tab_stop(true),
                more: Rc::default(),
            });
        state.update(cx, |s, cx| {
            while s.around.len() < n {
                s.around.push(cx.focus_handle());
            }
        });
        let around = state.read(cx).around.clone();
        let focused = (0..n).find(|&ix| around[ix].contains_focused(window, cx));
        let keep = focused.or(chosen).unwrap_or(0);

        let words: Vec<Pixels> = options.iter().map(|o| width(&o.label, window)).collect();
        let more_width = width(&more_words(n), window);
        let layout = fold(&words, more_width, state.read(cx).room, keep);
        let (widths, view) = layout.clone();
        let hidden = n - view.len();

        let fill = hsla(t.accent).opacity(chosen_fill(&t) as f32);
        let hover = hsla(t.accent).opacity((chosen_fill(&t) / 2.0) as f32);
        let ring = hsla(t.accent);
        let mut cells = div()
            .flex()
            .flex_shrink_0()
            .ml(-(span(&widths[..view.start]) + if view.start > 0 { LINE } else { px(0.0) }));
        for (ix, option) in options.iter().enumerate() {
            let on = chosen == Some(ix);
            if ix > 0 {
                cells = cells.child(between(!on && chosen != Some(ix - 1), cx));
            }
            let selector = format!("{id}-{ix}");
            let (click, a11y) = (option.choose.clone(), option.choose.clone());
            let hint = option.hint;
            let show_hint = focused == Some(ix) && window.last_input_was_keyboard();
            let tab = Tab::new(ix)
                .selected(on)
                .set_position(ix + 1, n)
                .accessibility_label(option.label.clone())
                .debug_selector(move || selector.clone())
                .on_click(move |_, w, cx| click(w, cx))
                // A screen reader's press reaches a tab out of view (DESIGN.md §16).
                .on_a11y_action(AccessibleAction::Click, move |_, w, cx| a11y(w, cx))
                .when_some(hint, |tab, hint| {
                    tab.aria_description(hint).tooltip(move |w, cx| {
                        gpui_component::tooltip::Tooltip::new(hint).build(w, cx)
                    })
                })
                .relative()
                .w(widths[ix])
                .h(HEIGHT)
                .px(px(SIDE))
                .pb(ACCENT_LINE)
                .rounded_t_md()
                .text_size(TEXT)
                .line_height(gpui::relative(1.5))
                .text_color(hsla(if on { t.text } else { t.text_secondary }))
                .when(on, |tab| tab.bg(fill).font_weight(FontWeight::SEMIBOLD))
                // Always registered: a tab without a hover style keeps a stale one drawn.
                .hover(move |s| s.bg(if on { fill } else { hover }).text_color(hsla(t.text)))
                // Inside the cell, so nothing moves or clips it.
                .focus_visible(move |s| {
                    s.shadow(vec![gpui::BoxShadow {
                        color: ring,
                        offset: gpui::point(px(0.0), px(0.0)),
                        blur_radius: px(0.0),
                        spread_radius: ACCENT_LINE,
                        inset: true,
                    }])
                })
                .child(div().min_w_0().truncate().child(option.label.clone()))
                .when(on, |tab| {
                    tab.child(
                        div()
                            .absolute()
                            .left_0()
                            .right_0()
                            .bottom_0()
                            .h(ACCENT_LINE)
                            .bg(hsla(t.accent)),
                    )
                });
            cells = cells.child(
                div()
                    .flex_shrink_0()
                    .track_focus(&around[ix])
                    .child(tab)
                    .when_some(hint.filter(|_| show_hint), |d, hint| {
                        d.relative().child(hint_card(hint, cx))
                    }),
            );
        }

        let list = Tabs::new(id.clone()).flex_shrink_0().child(
            div()
                .w(span(&widths[view.clone()]))
                .overflow_hidden()
                .child(cells),
        );
        let measured = state.downgrade();
        let laid_out = {
            move |bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App| {
                let room = bounds.size.width;
                let known = measured.update(cx, |s, _| s.room.replace(room));
                // This frame was drawn for another room: draw again once it is done.
                if known.is_ok_and(|known| known != Some(room))
                    && fold(&words, more_width, Some(room), keep) != layout
                {
                    let row = measured.clone();
                    window.on_next_frame(move |_, cx| {
                        row.update(cx, |_, cx| cx.notify()).ok();
                    });
                }
            }
        };
        let more = (hidden > 0).then(|| {
            let rest: Vec<usize> = (0..n).filter(|ix| !view.contains(ix)).collect();
            let quiet = chosen.is_none_or(|c| c + 1 != view.end);
            div()
                .flex()
                .flex_shrink_0()
                .child(between(quiet, cx))
                .child(more_button(&id, &options, rest, more_width, &state, cx))
        });
        let menu = {
            let choose: Vec<Choose> = options.iter().map(|o| o.choose.clone()).collect();
            state.update(cx, |s, cx| draw_menu(s, choose, window, cx))
        };

        div()
            .relative()
            .flex()
            .items_end()
            .gap_2()
            .w_full()
            .min_w_0()
            // The line the tabs sit on, across the page; the chosen tab's accent covers it.
            .child(
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .bottom_0()
                    .h(LINE)
                    .bg(hsla(t.border)),
            )
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .on_prepaint(laid_out)
                    .child(list)
                    .children(more),
            )
            // Level with the tabs' words.
            .children(end.map(|end| {
                div()
                    .flex()
                    .flex_shrink_0()
                    .items_center()
                    .h(HEIGHT)
                    .pb(ACCENT_LINE)
                    .child(end)
            }))
            .children(menu)
    }
}

fn more_words(hidden: usize) -> SharedString {
    format!("{hidden} more ▾").into()
}

/// "2 more ▾": how many tabs are not shown, and the menu that lists them.
fn more_button(
    id: &SharedString,
    options: &[TabOption],
    rest: Vec<usize>,
    width: Pixels,
    state: &gpui::Entity<State>,
    cx: &App,
) -> impl IntoElement {
    let open = state.read(cx).menu.is_some();
    let at = state.read(cx).more.clone();
    let place = at.clone();
    let words = more_words(rest.len());
    let name = match rest.len() {
        1 => "1 more tab".to_string(),
        n => format!("{n} more tabs"),
    };
    let items: Vec<Item<usize>> = rest
        .iter()
        .map(|&ix| Item::new(ix, format!("{id}-{ix}"), options[ix].label.clone()))
        .collect();
    let button = state.read(cx).button.clone();
    let state = state.downgrade();
    div()
        .flex()
        .items_center()
        .h(HEIGHT)
        .pb(ACCENT_LINE)
        .on_prepaint(move |bounds, _, _| place.set(bounds))
        .child(
            controls::button(format!("{id}-more"), words, Kind::Quiet)
                .accessibility_label(name.clone())
                .aria_expanded(open)
                .track_focus(&button)
                .selected(open)
                .w(width)
                .text_color(hsla(tokens(cx).text_secondary))
                .on_press(move |w, cx| {
                    let (items, name, at) = (items.clone(), name.clone(), at.get());
                    state
                        .update(cx, |s, cx| {
                            s.menu = match s.menu.take() {
                                Some(_) => None,
                                None => Some(
                                    Menu::open(items, At::Below(at), w, cx)
                                        .named("more-tabs", name),
                                ),
                            };
                            cx.notify();
                        })
                        .ok();
                }),
        )
}

fn draw_menu(
    s: &mut State,
    choose: Vec<Choose>,
    window: &mut Window,
    cx: &mut Context<State>,
) -> Option<AnyElement> {
    fn close(s: &mut State, window: &mut Window, cx: &mut Context<State>) {
        if let Some(menu) = s.menu.take() {
            menu.close(&s.button.clone(), window, cx);
            cx.notify();
        }
    }
    s.menu.as_ref().map(|menu| {
        menu.render(
            window,
            cx,
            move |s, ix, window, cx| {
                close(s, window, cx);
                if let Some(choose) = choose.get(ix) {
                    choose(window, cx);
                }
            },
            close,
            |s| s.menu.as_mut(),
        )
    })
}

/// A tab's hint under it while the keyboard is on it (a tooltip shows under the pointer only).
fn hint_card(hint: &'static str, cx: &App) -> impl IntoElement {
    let t = tokens(cx);
    div().absolute().top_full().left_0().child(
        gpui::deferred(
            gpui::anchored().snap_to_window().child(
                div()
                    .debug_selector(|| "tab-hint".into())
                    .mt_1()
                    .px_2()
                    .py_1()
                    .max_w(px(320.0))
                    .rounded_md()
                    .border_1()
                    .border_color(hsla(t.border))
                    .bg(hsla(t.raised))
                    .shadow_md()
                    .text_xs()
                    .text_color(hsla(t.text))
                    .child(hint),
            ),
        )
        .with_priority(2),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme;

    fn w(widths: &[f32]) -> Vec<Pixels> {
        widths.iter().map(|&w| px(w)).collect()
    }

    #[test]
    fn whole_tabs_are_shown_with_the_kept_one_among_them() {
        let widths = w(&[50.0, 100.0, 50.0, 100.0, 80.0]); // 384 with the four lines
        let more = px(60.0);
        let at = |room: f32, keep| fold(&widths, more, Some(px(room)), keep).1;
        assert_eq!(
            fold(&widths, more, None, 0).1,
            0..5,
            "before it is measured"
        );
        assert_eq!(at(384.0, 4), 0..5, "exactly enough room");
        // One pixel less: 383 - 61 = 322 for the tabs; the first four take 303.
        assert_eq!(at(383.0, 0), 0..4);
        assert_eq!(at(383.0, 3), 0..4);
        // The last tab brings its neighbours: 80+1+100+1+50 = 232, and 333 with the next.
        assert_eq!(at(383.0, 4), 2..5);
        assert_eq!(at(170.0, 1), 1..2);
        // Never none: the kept tab, however little room there is.
        assert_eq!(at(20.0, 3), 3..4);
        assert_eq!(fold(&widths, more, Some(px(121.0)), 3).0[3], px(60.0));
    }

    /// The chosen tab's words stay readable on its fill in every theme source of DESIGN.md §7.
    #[test]
    fn the_chosen_fill_keeps_the_words_contrast() {
        let mut themes = vec![theme::from_fallback(false), theme::from_fallback(true)];
        for accent in [
            Rgb::new(0x35, 0x84, 0xe4),
            Rgb::new(0xf5, 0xc2, 0x11),
            Rgb::new(0xe0, 0x1b, 0x24),
            Rgb::new(0x98, 0x41, 0xbb),
            Rgb::new(0x24, 0x1f, 0x31),
        ] {
            themes.push(theme::from_portal(false, Some(accent)));
            themes.push(theme::from_portal(true, Some(accent)));
        }
        for th in themes {
            let t = th.tokens;
            let fill = chosen_fill(&t);
            assert_eq!(fill, FILL, "{}: the drawn fill", th.source);
            for ground in [t.surface, t.raised] {
                let on = ground.mix(t.accent, fill);
                assert!(contrast(t.text, on) >= 4.5, "{}: chosen", th.source);
            }
        }
        // A theme whose text only just passes on its background gets a fainter fill.
        let mut faint = theme::from_fallback(false).tokens;
        faint.text = Rgb::new(0x70, 0x70, 0x70);
        faint.surface = Rgb::new(255, 255, 255);
        faint.raised = faint.surface;
        faint.accent = Rgb::new(0x20, 0x20, 0x20);
        assert!(chosen_fill(&faint) < FILL);
    }
}
