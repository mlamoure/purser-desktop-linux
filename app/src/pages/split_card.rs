//! The split card on screen (server decision 210; the web's `SplitCardBody` in a `DetailCard`):
//! what a split's category shows in the register and in the Overview's Recent transactions,
//! on hover and on keyboard focus. The content is `crate::splits::Card`; this module draws it
//! and keeps which card is open.
//!
//! - **Pointer:** the card opens after the pointer rests on the split's cell for
//!   [`HOVER_OPEN`] (the web's `HOVER_OPEN_MS`) and stays open while the pointer is on the cell
//!   or the card.
//! - **Keyboard:** the focused row's card is open while its list has the focus (the web opens
//!   a detail card on keyboard focus); Esc closes it until the focus moves on.
//! - **Screen readers:** the card is visual only, as on the web: the row's accessible name
//!   carries the card in words (`Card::spoken`), so a screen reader hears it once.
//!
//! The card is drawn over the page, attached under its cell (above it when there is no room
//! below), where the cell was last drawn: a page passes `track: true` for the cells whose card
//! may open (the focused row's, the hovered one's), so the other rows record nothing.

use crate::appearance::{hsla, tokens};
use crate::register::recorded::{ASKS_FIRST, LEFT_TO_PLACE, Recorded};
use crate::splits::{Card, CardLine, Changed, signed};
use crate::theme::{Rgb, Tokens, ensure_contrast};
use gpui::{
    Anchor, AnyElement, App, Bounds, Context, Pixels, Stateful, Task, anchored, canvas, deferred,
    div, point, prelude::*, px,
};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

/// How long the pointer rests on a split's cell before its card opens.
pub const HOVER_OPEN: Duration = Duration::from_millis(300);
/// How long the card stays after the pointer leaves, so it can move onto the card.
const HOVER_CLOSE: Duration = Duration::from_millis(150);

/// Which split card is open on a page and where its trigger was drawn. A key is the row's
/// transaction id.
#[derive(Default)]
pub struct SplitCards {
    /// The cell or card the pointer is on.
    hovered: Option<String>,
    /// The card the pointer opened.
    hover_open: Option<String>,
    timer: Option<Task<()>>,
    /// The keyboard's card Esc closed (until the focus moves to another row).
    dismissed: Option<String>,
    bounds: Rc<RefCell<HashMap<String, Bounds<Pixels>>>>,
    /// The card the event report last said was open.
    reported: Option<String>,
    /// No keyboard card until the person moves the focus ([`SplitCards::quiet`]).
    quiet: bool,
}

impl SplitCards {
    /// For a page that opens with the focus on a row (the register): the row the page put the
    /// focus on shows no card; the first row the person moves to does ([`SplitCards::moved`]).
    pub fn quiet() -> Self {
        SplitCards {
            quiet: true,
            ..Self::default()
        }
    }

    /// The person moved the keyboard focus (a key, a click, a screen reader's focus).
    pub fn moved(&mut self) {
        self.quiet = false;
    }

    /// The open card's key: the pointer's, else the focused row's (`keyboard`) unless Esc closed
    /// it.
    pub fn shown<'a>(&'a self, keyboard: Option<&'a str>) -> Option<&'a str> {
        let keyboard = keyboard.filter(|_| !self.quiet);
        self.hover_open
            .as_deref()
            .or_else(|| keyboard.filter(|k| self.dismissed.as_deref() != Some(*k)))
    }

    /// Whether the pointer opened a card or is resting on a cell (its cell then records where
    /// it is drawn).
    pub fn hovering(&self, key: &str) -> bool {
        self.hovered.as_deref() == Some(key) || self.hover_open.as_deref() == Some(key)
    }

    /// Esc: close the open card. False when none was open, so Esc goes on to the page.
    pub fn dismiss(&mut self, keyboard: Option<&str>) -> bool {
        if self.hover_open.take().is_some() {
            self.hovered = None;
            self.timer = None;
            return true;
        }
        match keyboard.filter(|_| !self.quiet) {
            Some(k) if self.dismissed.as_deref() != Some(k) => {
                self.dismissed = Some(k.to_string());
                true
            }
            _ => false,
        }
    }

    /// Called as the page draws, with where the keyboard's card would be now (the focused split
    /// row while its list has the focus): a card Esc closed opens again once the focus has moved
    /// on, and the event report (`split_card`) says which card opened or closed, and how.
    pub fn sync(&mut self, keyboard: Option<&str>, page: &'static str, cx: &mut App) {
        if self.dismissed.is_some() && self.dismissed.as_deref() != keyboard {
            self.dismissed = None;
        }
        let now = self.shown(keyboard).map(String::from);
        if now != self.reported {
            let by = if now.is_some() && now == self.hover_open {
                "pointer"
            } else {
                "keyboard"
            };
            crate::report::event(
                cx,
                "split_card",
                serde_json::json!({"page": page, "open": now, "closed": self.reported, "by": by}),
            );
            self.reported = now;
        }
    }

    /// The pointer entered or left a split's cell (or its card).
    pub fn hover<V: 'static>(
        &mut self,
        key: &str,
        on: bool,
        get: fn(&mut V) -> &mut SplitCards,
        cx: &mut Context<V>,
    ) {
        if on {
            self.hovered = Some(key.to_string());
            if self.hover_open.as_deref() == Some(key) {
                self.timer = None;
                return;
            }
            let key = key.to_string();
            self.timer = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(HOVER_OPEN).await;
                this.update(cx, |v, cx| {
                    let s = get(v);
                    if s.hovered.as_deref() == Some(key.as_str()) {
                        s.hover_open = Some(key);
                        cx.notify();
                    }
                })
                .ok();
            }));
        } else if self.hovered.as_deref() == Some(key) {
            self.hovered = None;
            let key = key.to_string();
            self.timer = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(HOVER_CLOSE).await;
                this.update(cx, |v, cx| {
                    let s = get(v);
                    if s.hovered.as_deref() != Some(key.as_str()) {
                        s.hover_open = None;
                        cx.notify();
                    }
                })
                .ok();
            }));
        }
        cx.notify();
    }

    /// The split's cell: the pointer's hover opens its card; with `track`, it records where it
    /// is drawn, for the card to attach to.
    pub fn trigger<V: 'static>(
        &self,
        key: &str,
        el: Stateful<gpui::Div>,
        track: bool,
        get: fn(&mut V) -> &mut SplitCards,
        cx: &mut Context<V>,
    ) -> Stateful<gpui::Div> {
        let k = key.to_string();
        let el = el
            .relative()
            .on_hover(cx.listener(move |v, on: &bool, _, cx| {
                get(v).hover(&k, *on, get, cx);
            }));
        if !track {
            return el;
        }
        let slot = self.bounds.clone();
        let key = key.to_string();
        el.child(
            canvas(
                move |bounds, window, cx| {
                    let mut m = slot.borrow_mut();
                    if m.get(&key) != Some(&bounds) {
                        // Rows come and go as a list scrolls: keep the map small.
                        if m.len() > 64 {
                            m.clear();
                        }
                        m.insert(key.clone(), bounds);
                        // After this frame: a refresh asked for while drawing is dropped, and the
                        // card would wait for whatever redraws the window next.
                        window.defer(cx, |window, _| window.refresh());
                    }
                },
                |_, _, _, _| {},
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full(),
        )
    }

    /// The open card over the page, attached to its cell; none when `key`'s card is not open or
    /// its cell has not been drawn yet.
    pub fn overlay<V: 'static>(
        &self,
        key: &str,
        keyboard: Option<&str>,
        card: &Card,
        currency: &str,
        get: fn(&mut V) -> &mut SplitCards,
        cx: &mut Context<V>,
    ) -> Option<AnyElement> {
        if self.shown(keyboard) != Some(key) {
            return None;
        }
        let el = card_el(card, currency, cx);
        self.overlay_with(key, el, get, cx)
    }

    /// A recommendation's preview over the page, attached to its chip (purser#1486, L62): the
    /// same pointer and keyboard rules as a split's card, keyed `<row id>#<kind>`.
    pub fn preview_overlay<V: 'static>(
        &self,
        key: &str,
        keyboard: Option<&str>,
        preview: &crate::register::rows::Preview,
        currency: &str,
        get: fn(&mut V) -> &mut SplitCards,
        cx: &mut Context<V>,
    ) -> Option<AnyElement> {
        if self.shown(keyboard) != Some(key) {
            return None;
        }
        let el = preview_el(preview, currency, cx);
        self.overlay_with(key, el, get, cx)
    }

    fn overlay_with<V: 'static>(
        &self,
        key: &str,
        el: Stateful<gpui::Div>,
        get: fn(&mut V) -> &mut SplitCards,
        cx: &mut Context<V>,
    ) -> Option<AnyElement> {
        let target = *self.bounds.borrow().get(key)?;
        let k = key.to_string();
        let el = el.on_hover(cx.listener(move |v, on: &bool, _, cx| {
            get(v).hover(&k, *on, get, cx);
        }));
        Some(
            deferred(
                anchored()
                    .attach(target, Anchor::BottomLeft)
                    .anchor(Anchor::TopLeft)
                    .offset(point(px(0.), px(6.)))
                    .snap_to_window_with_margin(px(8.))
                    .child(el),
            )
            .with_priority(2)
            .into_any_element(),
        )
    }
}

/// The card's frame over the page.
fn frame(id: &'static str, width: f32, cx: &App) -> Stateful<gpui::Div> {
    let t = tokens(cx);
    div()
        .id(id)
        .debug_selector(move || id.into())
        .w(px(width))
        .px_4()
        .pt(px(14.))
        .pb_3()
        .flex()
        .flex_col()
        .gap(px(14.))
        .rounded_lg()
        .border_1()
        .border_color(hsla(t.border))
        .bg(hsla(t.raised))
        .text_color(hsla(t.text))
        .text_sm()
        .shadow_lg()
}

/// The card's title and what it is under it.
fn header(title: String, sub: Option<String>, cx: &App) -> gpui::Div {
    let t = tokens(cx);
    div()
        .flex()
        .flex_col()
        .gap(px(2.))
        .child(div().font_weight(gpui::FontWeight::SEMIBOLD).child(title))
        .when_some(sub, |d, sub| {
            d.child(
                div()
                    .text_xs()
                    .text_color(hsla(t.text_secondary))
                    .child(sub),
            )
        })
}

/// An amount with its sign, money in in the positive colour.
fn amount_el(value: &str, currency: &str, positive: Rgb) -> gpui::Div {
    let money_in = crate::money::Amount::parse(value).is_some_and(|a| a.is_positive());
    div()
        .flex_shrink_0()
        .whitespace_nowrap()
        .when(money_in, |d| d.text_color(hsla(positive)))
        .child(signed(value, currency))
}

/// How much of the warning colour a changed line's ground takes.
const TINT: f64 = 0.14;

/// The colours of a tinted (warning) row on `ground`: its fill, and the text on it, each moved
/// toward the text colour until it reads at 4.5:1 there.
struct Tint {
    fill: Rgb,
    text: Rgb,
    secondary: Rgb,
    warning: Rgb,
    positive: Rgb,
}

fn tint(t: &Tokens, ground: Rgb) -> Tint {
    let fill = ground.mix(t.warning, TINT);
    let text = ensure_contrast(t.text, fill, 4.5, t.text);
    let on = |c: Rgb| ensure_contrast(c, fill, 4.5, text);
    Tint {
        fill,
        text,
        secondary: on(t.text_secondary),
        warning: on(t.warning),
        positive: on(t.positive),
    }
}

/// A tinted row, its fill reaching past the text's edges.
fn tinted_row(c: &Tint) -> gpui::Div {
    div()
        .mx(px(-8.))
        .px_2()
        .py_1()
        .rounded_md()
        .bg(hsla(c.fill))
        .text_color(hsla(c.text))
}

/// The line that takes a match's difference: tinted, its scheduled amount struck through beside
/// "difference −$5.22"; a line added for it says "added line" (purser#1573).
fn changed_line(l: &CardLine, change: &Changed, currency: &str, c: &Tint) -> gpui::Div {
    tinted_row(c)
        .debug_selector(|| "changed-line".into())
        .flex()
        .flex_col()
        .child(
            div()
                .flex()
                .justify_between()
                .gap_4()
                .font_weight(gpui::FontWeight::MEDIUM)
                .child(div().min_w_0().child(l.name.clone()))
                .child(amount_el(&l.amount, currency, c.positive)),
        )
        .child(
            div()
                .flex()
                .justify_between()
                .gap_4()
                .text_xs()
                .child(
                    div()
                        .text_color(hsla(c.warning))
                        .child(match &change.scheduled {
                            Some(_) => {
                                format!("difference {}", signed(&change.difference, currency))
                            }
                            None => "added line".to_string(),
                        }),
                )
                .when_some(change.scheduled.as_ref(), |d, scheduled| {
                    d.child(
                        div()
                            .flex_shrink_0()
                            .text_color(hsla(c.secondary))
                            .line_through()
                            .child(signed(scheduled, currency)),
                    )
                }),
        )
}

/// The lines under their groups: each group's heading and subtotal, or, when there is one group,
/// each line's share; an account line still waiting for its bank row marked under it, this
/// account's line set off, a match's changed line tinted.
fn groups(card: &Card, currency: &str, ground: Rgb, cx: &App) -> Vec<gpui::Div> {
    let t = tokens(cx);
    let shares = !card.grouped();
    let changed = tint(&t, ground);
    let line = |l: &CardLine| {
        if let Some(change) = &l.changed {
            return changed_line(l, change, currency, &changed);
        }
        let row = div()
            .flex()
            .items_center()
            .gap_2()
            .when(l.this_account, |d| {
                d.px_2()
                    .py(px(2.))
                    .rounded_md()
                    .bg(hsla(t.positive).opacity(0.14))
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap_2()
                    .when(l.this_account, |d| d.font_weight(gpui::FontWeight::MEDIUM))
                    .child(l.name.clone())
                    .when(l.this_account, |d| {
                        d.child(
                            div()
                                .text_xs()
                                .text_color(hsla(t.positive))
                                .child("this account"),
                        )
                    }),
            )
            .when_some(l.share.filter(|_| shares), |d, p| {
                d.child(
                    div()
                        .w(px(40.))
                        .flex()
                        .justify_end()
                        .text_color(hsla(t.text_secondary))
                        .child(format!("{p}%")),
                )
            })
            .child(
                amount_el(&l.amount, currency, t.positive)
                    .when(l.this_account, |d| d.font_weight(gpui::FontWeight::MEDIUM)),
            );
        div().flex().flex_col().child(row).when(l.waiting, |d| {
            d.child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .text_xs()
                    .text_color(hsla(t.warning))
                    .child(div().size(px(6.)).rounded_full().bg(hsla(t.warning)))
                    .child("Waiting for its bank transaction"),
            )
        })
    };
    card.groups
        .iter()
        .map(|g| {
            div()
                .flex()
                .flex_col()
                .gap_1()
                .when(card.grouped(), |d| {
                    d.child(
                        div()
                            .flex()
                            .justify_between()
                            .gap_4()
                            .text_xs()
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(hsla(t.text_secondary))
                            .child(g.key.title())
                            .child(signed(&g.subtotal, currency)),
                    )
                })
                .children(g.lines.iter().map(line))
        })
        .collect()
}

/// The card's last figure, under a line.
fn total(card: &Card, currency: &str, cx: &App) -> gpui::Div {
    let t = tokens(cx);
    div()
        .flex()
        .justify_between()
        .gap_4()
        .pt(px(10.))
        .border_t_1()
        .border_color(hsla(t.border))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .child(div().min_w_0().child(card.total_label.clone()))
        .child(amount_el(&card.total, currency, t.positive))
}

/// The card, drawn as the web draws it: the header, the lines under their groups ([`groups`]),
/// then the total and the quiet hint. Visual only: nothing in it is an accessibility node (its
/// trigger says the same words).
pub fn card_el(card: &Card, currency: &str, cx: &App) -> Stateful<gpui::Div> {
    let t = tokens(cx);
    frame("split-card", 320., cx)
        .child(header(card.title.clone(), card.sub.clone(), cx))
        .children(groups(card, currency, t.raised, cx))
        .child(total(card, currency, cx))
        .when_some(card.hint, |d, hint| {
            d.child(
                div()
                    .text_xs()
                    .text_color(hsla(t.text_secondary))
                    .child(hint),
            )
        })
}

/// A labelled fact: the label quiet, its value at the right.
fn fact(label: &'static str, value: String, cx: &App) -> gpui::Div {
    let t = tokens(cx);
    div()
        .flex()
        .justify_between()
        .gap_4()
        .child(
            div()
                .min_w_0()
                .text_color(hsla(t.text_secondary))
                .child(label),
        )
        .child(
            div()
                .min_w_0()
                .text_right()
                .when(label.to_ascii_lowercase().contains("amount"), |d| {
                    d.font_weight(gpui::FontWeight::SEMIBOLD)
                })
                .child(value),
        )
}

/// "Recorded as" and the lines a match records its bank row with (purser#1573): grouped, the
/// line that takes the difference tinted, what is left to place, and the bank row's total. Empty
/// for a match of one category or a transfer. `ground` is what it is drawn on.
pub fn recorded_lines(r: &Recorded, currency: &str, ground: Rgb, cx: &App) -> Option<gpui::Div> {
    let card = r.lines.as_ref()?;
    let t = tokens(cx);
    let c = tint(&t, ground);
    Some(
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_4()
                    .child(
                        div()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child("Recorded as"),
                    )
                    .when(r.asks_first, |d| {
                        d.child(
                            div()
                                .debug_selector(|| "asks-first".into())
                                .flex_shrink_0()
                                .px_2()
                                .rounded_full()
                                .bg(hsla(c.fill))
                                .text_color(hsla(c.warning))
                                .text_xs()
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .child(ASKS_FIRST),
                        )
                    }),
            )
            .children(groups(card, currency, ground, cx))
            .when_some(r.left.as_ref(), |d, left| {
                d.child(
                    tinted_row(&c)
                        .debug_selector(|| "left-to-place".into())
                        .flex()
                        .justify_between()
                        .gap_4()
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .child(div().text_color(hsla(c.warning)).child(LEFT_TO_PLACE))
                        .child(div().flex_shrink_0().child(signed(left, currency))),
                )
            })
            .child(total(card, currency, cx)),
    )
}

/// A recommended match's preview (the web's `RecommendedMatchBody`): what it matches, the
/// scheduled and the bank amount with their difference, and what the row is recorded as.
fn recorded_el(title: &'static str, r: &Recorded, currency: &str, cx: &App) -> Stateful<gpui::Div> {
    let t = tokens(cx);
    frame("recommendation-card", 360., cx)
        .child(header(title.into(), Some(r.subject.clone()), cx))
        .child(
            // The figures side by side; one that does not fit goes under the others, whole.
            div()
                .flex()
                .flex_wrap()
                .justify_between()
                .gap_x_3()
                .gap_y_1()
                .p_2()
                .rounded_md()
                .bg(hsla(t.text).opacity(0.06))
                .children(r.figures.iter().map(|(label, value)| {
                    div()
                        .flex_shrink_0()
                        .child(
                            div()
                                .text_xs()
                                .text_color(hsla(t.text_secondary))
                                .child(*label),
                        )
                        .child(
                            div()
                                .whitespace_nowrap()
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .child(signed(value, currency)),
                        )
                })),
        )
        .children(recorded_lines(r, currency, t.raised, cx))
        .when_some(r.category.clone(), |d, c| d.child(fact("Category", c, cx)))
}

/// A recommendation's preview (the web's `RecommendedMatchBody` and `RecommendedTransferBody`
/// in a Detail card): its title and what it is, its labelled facts and the lines it would book
/// (grouped as the split card groups them); a recommended split's preview is its lines' card
/// alone. Visual only: the chip and the row's spoken name say the same words.
pub fn preview_el(
    p: &crate::register::rows::Preview,
    currency: &str,
    cx: &App,
) -> Stateful<gpui::Div> {
    if let Some(r) = &p.recorded {
        return recorded_el(p.title, r, currency, cx);
    }
    if p.facts.is_empty()
        && p.sub.is_none()
        && let Some(card) = &p.lines
    {
        return card_el(card, currency, cx);
    }
    frame("recommendation-card", 320., cx)
        .child(header(p.title.into(), p.sub.clone(), cx))
        .child(
            div().flex().flex_col().gap_1().children(
                p.facts
                    .iter()
                    .map(|(label, value)| fact(label, value.clone(), cx)),
            ),
        )
        .when_some(p.lines.as_ref(), |d, card| {
            d.child(card_el(card, currency, cx).shadow_none())
        })
}

#[cfg(test)]
mod tests {
    use super::{SplitCards, tint};
    use crate::theme::{self, Rgb, contrast};

    /// Every word on a tinted line reads at 4.5:1 in every theme source of DESIGN.md §7, on the
    /// card and on a selected card.
    #[test]
    fn a_changed_lines_words_keep_contrast_on_the_tint() {
        let mut themes = vec![theme::from_fallback(false), theme::from_fallback(true)];
        for accent in [Rgb::new(0x35, 0x84, 0xe4), Rgb::new(0xf5, 0xc2, 0x11)] {
            themes.push(theme::from_portal(false, Some(accent)));
            themes.push(theme::from_portal(true, Some(accent)));
        }
        for th in themes {
            let t = th.tokens;
            for ground in [t.raised, t.selected_row] {
                let c = tint(&t, ground);
                assert_ne!(c.fill, ground, "{}: the line is tinted", th.source);
                for word in [c.text, c.secondary, c.warning, c.positive] {
                    assert!(contrast(word, c.fill) >= 4.5, "{}", th.source);
                }
            }
        }
    }

    #[test]
    fn the_keyboard_card_follows_the_focus_and_esc() {
        let mut c = SplitCards::default();
        assert_eq!(c.shown(Some("t1")), Some("t1"));
        assert!(c.dismiss(Some("t1")), "Esc closes the open card");
        assert_eq!(c.shown(Some("t1")), None);
        assert!(!c.dismiss(Some("t1")), "nothing left to close: Esc goes on");
        assert_eq!(c.shown(Some("t2")), Some("t2"), "another row's card opens");
    }

    #[test]
    fn a_quiet_page_shows_no_card_until_the_person_moves() {
        let mut c = SplitCards::quiet();
        assert_eq!(c.shown(Some("t1")), None, "the row the page opened on");
        assert!(!c.dismiss(Some("t1")));
        c.moved();
        assert_eq!(c.shown(Some("t1")), Some("t1"));
    }
}
