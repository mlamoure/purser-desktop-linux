//! "Also match this bank text next time" (purser#1622): what a match by hand offers when the
//! schedule's Bank text did not take the bank transaction. The offered text stands in a field the
//! person can change before Add; what is sent is what the field holds. Needs attention draws it
//! on the card of the match and the register where the match was made; the page that holds it
//! sends it.

use crate::appearance::{hsla, tokens};
use crate::bills::api::{BankText, BankTextOffer};
use crate::kit::controls;
use crate::kit::field::tag;
use crate::ui::{self, PressExt as _};
use gpui::{
    Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement, Render, Role, SharedString,
    Window, div, prelude::*, rems,
};
use gpui_component::Disableable as _;
use gpui_component::input::{Enter, Input, InputEvent, InputState, MoveDown, MoveUp};

pub enum OfferEvent {
    /// Add this text to the schedule.
    Add(String),
    /// No thanks: the offer goes, the match stays.
    Close,
    /// The person typed after a refusal: its words are out of date.
    Edited,
}

pub struct OfferField {
    /// Names its parts ("bank-text-offer", "bank-text-offer-add").
    id: SharedString,
    pub offer: BankTextOffer,
    /// Names the schedule where the offer stands outside its card.
    label: SharedString,
    input: Entity<InputState>,
    /// On the register it is a notice of its own: a box.
    boxed: bool,
    busy: bool,
    error: Option<String>,
}

impl EventEmitter<OfferEvent> for OfferField {}

impl OfferField {
    pub fn new(
        id: impl Into<SharedString>,
        offer: BankTextOffer,
        named: bool,
        boxed: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(offer.text.clone())
                .validate(|text, _| text.chars().count() <= BankText::MAX)
        });
        let label = if named {
            offer.label_with_name().into()
        } else {
            BankTextOffer::LABEL.into()
        };
        cx.subscribe_in(&input, window, |this, _, ev: &InputEvent, _, cx| match ev {
            InputEvent::Change => {
                if this.error.take().is_some() {
                    cx.emit(OfferEvent::Edited);
                }
                cx.notify();
            }
            InputEvent::PressEnter { .. } => this.add(cx),
            _ => {}
        })
        .detach();
        OfferField {
            id: id.into(),
            offer,
            label,
            input,
            boxed,
            busy: false,
            error: None,
        }
    }

    pub fn text(&self, cx: &gpui::App) -> String {
        self.input.read(cx).value().trim().to_string()
    }

    /// A text needs a letter or a digit.
    fn ready(&self, cx: &gpui::App) -> bool {
        let text = BankText {
            text: self.text(cx),
            anywhere: false,
        };
        !self.busy && text.size() > 0
    }

    fn add(&mut self, cx: &mut Context<Self>) {
        if self.ready(cx) {
            cx.emit(OfferEvent::Add(self.text(cx)));
        }
    }

    /// The write is under way, or it came back refused with the server's words.
    pub fn set_state(&mut self, busy: bool, error: Option<String>, cx: &mut Context<Self>) {
        if self.busy != busy || self.error != error {
            (self.busy, self.error) = (busy, error);
            cx.notify();
        }
    }
}

impl Focusable for OfferField {
    fn focus_handle(&self, cx: &gpui::App) -> FocusHandle {
        self.input.read(cx).focus_handle(cx)
    }
}

impl Render for OfferField {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = tokens(cx);
        let id = self.id.to_string();
        let named = |part: &str| format!("{id}-{part}");
        let ready = self.ready(cx);
        div()
            .id(self.id.clone())
            .debug_selector({
                let id = id.clone();
                move || id.clone()
            })
            .role(Role::Group)
            .aria_label(self.label.clone())
            // Enter, Up and Down go on from a field of one line: here they would open or move
            // the selected card of the list around it.
            .on_action(|_: &Enter, _, _| {})
            .on_action(|_: &MoveUp, _, _| {})
            .on_action(|_: &MoveDown, _, _| {})
            // A press in the field is the field's, not the card's under it.
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .flex()
            .flex_col()
            .gap_1()
            .text_sm()
            .when(self.boxed, |d| {
                d.px_3()
                    .py_2()
                    .rounded_md()
                    .border_1()
                    .border_color(hsla(t.border))
                    .bg(hsla(t.raised))
            })
            .child(div().child(self.label.clone()))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(
                        tag(
                            named("text"),
                            Input::new(&self.input).aria_label(self.label.clone()),
                        )
                        .flex_1()
                        .min_w(rems(12.))
                        .max_w(rems(26.)),
                    )
                    .child(tag(
                        named("add"),
                        ui::button(named(if ready { "add" } else { "add-off" }), "Add")
                            .accessibility_label("Add this bank text")
                            .loading(self.busy)
                            .disabled(!ready)
                            .on_press(ui::pressed(cx, |this: &mut Self, _, cx| this.add(cx))),
                    ))
                    .child(tag(
                        named("close"),
                        controls::button(named("close"), "No thanks", controls::Kind::Quiet)
                            .on_press(ui::pressed(cx, |_: &mut Self, _, cx| {
                                cx.emit(OfferEvent::Close)
                            })),
                    )),
            )
            .when_some(self.error.clone(), |d, e| {
                d.child(
                    div()
                        .id(named("error"))
                        .debug_selector({
                            let id = named("error");
                            move || id.clone()
                        })
                        .role(Role::Alert)
                        .aria_label(e.clone())
                        .text_color(hsla(t.negative))
                        .child(e),
                )
            })
    }
}
