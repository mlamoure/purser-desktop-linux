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
use crate::splits::{Card, CardLine, signed};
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
                move |bounds, window, _| {
                    let mut m = slot.borrow_mut();
                    if m.get(&key) != Some(&bounds) {
                        // Rows come and go as a list scrolls: keep the map small.
                        if m.len() > 64 {
                            m.clear();
                        }
                        m.insert(key.clone(), bounds);
                        window.refresh();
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

/// The card, drawn as the web draws it: the header, each group's heading and subtotal (or each
/// line's share), the lines largest first, an account line still waiting for its bank row
/// marked under it, this account's line set off, then the total and the quiet hint. Visual
/// only: nothing in it is an accessibility node (its trigger says the same words).
pub fn card_el(card: &Card, currency: &str, cx: &App) -> Stateful<gpui::Div> {
    let t = tokens(cx);
    let amount = |value: &str, strong: bool| {
        let positive = crate::money::Amount::parse(value).is_some_and(|a| a.is_positive());
        div()
            .flex_shrink_0()
            .whitespace_nowrap()
            .when(positive, |d| d.text_color(hsla(t.positive)))
            .when(strong, |d| d.font_weight(gpui::FontWeight::MEDIUM))
            .child(signed(value, currency))
    };
    let shares = !card.grouped();
    let line = |l: &CardLine| {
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
            .child(amount(&l.amount, l.this_account));
        div().flex().flex_col().child(row).when(l.waiting, |d| {
            d.child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .text_xs()
                    .text_color(hsla(t.warning))
                    .child(div().size(px(6.)).rounded_full().bg(hsla(t.warning)))
                    .child("Waiting for its bank row"),
            )
        })
    };
    let mut body = div()
        .id("split-card")
        .debug_selector(|| "split-card".into())
        .w(px(320.))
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
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(
                    div()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .child(card.title.clone()),
                )
                .when_some(card.sub.clone(), |d, sub| {
                    d.child(
                        div()
                            .text_xs()
                            .text_color(hsla(t.text_secondary))
                            .child(sub),
                    )
                }),
        );
    for g in &card.groups {
        let mut group = div().flex().flex_col().gap_1();
        if card.grouped() {
            group = group.child(
                div()
                    .flex()
                    .justify_between()
                    .gap_4()
                    .text_xs()
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(hsla(t.text_secondary))
                    .child(g.key.title())
                    .child(signed(&g.subtotal, currency)),
            );
        }
        for l in &g.lines {
            group = group.child(line(l));
        }
        body = body.child(group);
    }
    body.child(
        div()
            .flex()
            .justify_between()
            .gap_4()
            .pt(px(10.))
            .border_t_1()
            .border_color(hsla(t.border))
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .child(div().min_w_0().child(card.total_label.clone()))
            .child(amount(&card.total, false)),
    )
    .when_some(card.hint, |d, hint| {
        d.child(
            div()
                .text_xs()
                .text_color(hsla(t.text_secondary))
                .child(hint),
        )
    })
}

/// A recommendation's preview (the web's `RecommendedMatchBody` and `RecommendedTransferBody`
/// in a Detail card): its title and what it is, its labelled facts, the lines it would book
/// (grouped as the split card groups them) and the quiet hint. A recommended split's preview is
/// its lines' card alone. Visual only: the chip and the row's spoken name say the same words.
pub fn preview_el(
    p: &crate::register::rows::Preview,
    currency: &str,
    cx: &App,
) -> Stateful<gpui::Div> {
    if p.facts.is_empty()
        && p.sub.is_none()
        && let Some(card) = &p.lines
    {
        return card_el(card, currency, cx);
    }
    let t = tokens(cx);
    div()
        .id("recommendation-card")
        .debug_selector(|| "recommendation-card".into())
        .w(px(320.))
        .px_4()
        .pt(px(14.))
        .pb_3()
        .flex()
        .flex_col()
        .gap(px(12.))
        .rounded_lg()
        .border_1()
        .border_color(hsla(t.border))
        .bg(hsla(t.raised))
        .text_color(hsla(t.text))
        .text_sm()
        .shadow_lg()
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(div().font_weight(gpui::FontWeight::SEMIBOLD).child(p.title))
                .when_some(p.sub.clone(), |d, sub| {
                    d.child(
                        div()
                            .text_xs()
                            .text_color(hsla(t.text_secondary))
                            .child(sub),
                    )
                }),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .children(p.facts.iter().map(|(label, value)| {
                    div()
                        .flex()
                        .justify_between()
                        .gap_4()
                        .child(
                            div()
                                .min_w_0()
                                .text_color(hsla(t.text_secondary))
                                .child(*label),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .text_right()
                                .when(label.to_ascii_lowercase().contains("amount"), |d| {
                                    d.font_weight(gpui::FontWeight::SEMIBOLD)
                                })
                                .child(value.clone()),
                        )
                })),
        )
        .when_some(p.lines.as_ref(), |d, card| {
            d.child(card_el(card, currency, cx).shadow_none())
        })
        .when(!p.hint.is_empty(), |d| {
            d.child(
                div()
                    .text_xs()
                    .text_color(hsla(t.text_secondary))
                    .child(p.hint),
            )
        })
}

#[cfg(test)]
mod tests {
    use super::SplitCards;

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
