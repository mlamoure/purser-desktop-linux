//! Pieces every agent view draws the same way: an answer's text (the Markdown subset), anchor
//! and reference chips, the Ask / Have it change something switch, and "Show what changed".

use crate::agent::api::{ApiAnchor, Changes, Mode, ResolvedRef};
use crate::agent::markdown::{self, Block, Span};
use crate::agent::{time, words};
use crate::appearance::{hsla, tokens};
use crate::theme::Tokens;
use crate::ui;
use crate::ui::PressExt as _;
use gpui::{
    AnyElement, App, Div, FontStyle, FontWeight, HighlightStyle, IntoElement, Role, SharedString,
    StyledText, Window, div, prelude::*,
};
use gpui_component::Sizable as _;

/// An answer's text, block by block. The container carries the whole text as its accessible
/// name, so a screen reader reads the answer as one paragraph.
pub fn answer_text(id: impl Into<SharedString>, text: &str, cx: &App) -> gpui::Stateful<Div> {
    let t = tokens(cx);
    let blocks = markdown::parse(text);
    let spoken = markdown::plain_text(&blocks);
    div()
        .id(gpui::ElementId::Name(id.into()))
        .role(Role::Paragraph)
        .aria_label(spoken)
        .flex()
        .flex_col()
        .gap_2()
        .text_color(hsla(t.text))
        .children(blocks.iter().map(|b| block(b, &t)))
}

fn block(b: &Block, t: &Tokens) -> AnyElement {
    match b {
        Block::Paragraph(spans) => styled(spans, t).into_any_element(),
        Block::List { ordered, items } => div()
            .flex()
            .flex_col()
            .gap_1()
            .pl_2()
            .children(items.iter().enumerate().map(|(i, spans)| {
                let mark = if *ordered {
                    format!("{}.", i + 1)
                } else {
                    "•".into()
                };
                div()
                    .flex()
                    .gap_2()
                    .child(div().flex_shrink_0().child(mark))
                    .child(div().flex_1().min_w_0().child(styled(spans, t)))
            }))
            .into_any_element(),
        Block::Code(code) => div()
            .p_2()
            .rounded_md()
            .bg(hsla(t.surface))
            .text_sm()
            .font_family(crate::fonts::monospace())
            .child(code.clone())
            .into_any_element(),
    }
}

fn styled(spans: &[Span], t: &Tokens) -> StyledText {
    let mut text = String::new();
    let mut runs = Vec::new();
    for s in spans {
        let start = text.len();
        text.push_str(&s.text);
        if s.strong || s.em || s.code {
            runs.push((
                start..text.len(),
                HighlightStyle {
                    font_weight: s.strong.then_some(FontWeight::BOLD),
                    font_style: s.em.then_some(FontStyle::Italic),
                    background_color: s.code.then(|| hsla(t.surface)),
                    ..Default::default()
                },
            ));
        }
    }
    StyledText::new(text).with_highlights(runs)
}

/// A non-interactive chip: an item picked for the request being written (the Ask popover).
pub fn anchor_chip(anchor: &ApiAnchor, cx: &App) -> Div {
    let t = tokens(cx);
    chip(&anchor.display(), &t)
}

/// An "About" chip of a sent message (R1): it names the item the question was about and opens
/// it (its row, account, holding or page), as the web's `AnchorChips`.
pub fn about_chip(id: impl Into<SharedString>, anchor: &ApiAnchor) -> AnyElement {
    let words = format!("About · {}", anchor.display());
    let a = anchor.clone();
    chip_button(id, words, move |w, cx| {
        crate::shell::agent_panel::open_anchor(&a, w, cx)
    })
}

/// A chip that opens what it names: a quiet button in the agent's words, its whole label in the
/// tooltip when the panel is too narrow to show it.
fn chip_button(
    id: impl Into<SharedString>,
    words: String,
    on_open: impl Fn(&mut Window, &mut App) + 'static,
) -> AnyElement {
    let id: SharedString = id.into();
    let selector = id.to_string();
    crate::kit::controls::button(id, words.clone(), crate::kit::controls::Kind::Standard)
        .max_w_full()
        .tooltip(format!("Show {words}"))
        .debug_selector(move || selector.clone())
        // In the panel's scrolled body: a screen reader's press must reach it out of view (#38).
        .on_press(on_open)
        .into_any_element()
}

/// A button whose words wrap onto more lines instead of being cut off (a suggested change,
/// R2): the kit's standard button, as tall as its words.
pub fn wrapping_button(
    id: impl Into<SharedString>,
    words: impl Into<SharedString>,
) -> gpui_component::button::Button {
    let id: SharedString = id.into();
    let words: SharedString = words.into();
    let selector = id.to_string();
    crate::kit::controls::styled(
        gpui_component::button::Button::new(gpui::ElementId::Name(id.clone()))
            .accessibility_id(id)
            .accessibility_label(words.clone())
            .debug_selector(move || selector.clone())
            .with_size(gpui_component::Size::Small)
            .child(div().w_full().whitespace_normal().text_left().child(words)),
        crate::kit::controls::Kind::Standard,
    )
    .w_full()
    .h_auto()
    .py_1()
}

fn chip(label: &str, t: &Tokens) -> Div {
    div()
        .max_w_full()
        .px_2()
        .rounded_md()
        .border_1()
        .border_color(hsla(t.agent))
        .text_sm()
        .text_color(hsla(t.agent))
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis()
        .child(label.to_string())
}

/// Only offer links to destinations that can resolve the reference.
pub fn reachable(kind: &str) -> bool {
    matches!(
        kind,
        "transaction" | "account" | "schedule" | "holding" | "lot" | "budget" | "category" | "rule"
    )
}

/// A reference chip from an answer, in `words` (a transaction told apart from its payee's
/// others, R2): it opens the item (its row, its holding, its page).
pub fn ref_chip(
    id: impl Into<SharedString>,
    r: &ResolvedRef,
    words: String,
    cx: &App,
) -> AnyElement {
    let t = tokens(cx);
    if !reachable(&r.kind) {
        return chip(&words, &t).into_any_element();
    }
    let (kind, target) = (r.kind.clone(), r.id.clone());
    chip_button(id, words, move |w, cx| {
        crate::shell::agent_panel::open_ref(&kind, &target, w, cx)
    })
}

/// The Ask / Have it change something switch: the kit's segmented control (one of two), each
/// segment's pointer path `{id}-0` and `{id}-1`.
pub fn mode_switch(
    id: &'static str,
    current: Mode,
    on_pick: impl Fn(Mode, &mut Window, &mut App) + 'static,
) -> Div {
    // In a row of its own, as wide as its segments.
    div().flex().child(crate::kit::controls::segmented(
        id,
        &[
            (Mode::Question, Mode::Question.switch_label()),
            (Mode::Change, Mode::Change.switch_label()),
        ],
        current,
        std::rc::Rc::new(on_pick),
    ))
}

/// "Show what changed": the agent's own list, then Purser's record with before and after values
/// and undo hints.
pub fn what_changed(changes: &Changes, name: &str, now: i64, cx: &App) -> gpui::Stateful<Div> {
    let t = tokens(cx);
    let total = changes.total();
    let head = if total > 0 {
        format!("Thread total · changed {total}")
    } else {
        "Thread total · made no changes".into()
    };
    let small = |s: String| div().text_sm().text_color(hsla(t.text_secondary)).child(s);
    let mut reported = div().flex().flex_col().gap_1();
    if changes.reported.is_empty() {
        reported = reported.child(small("No changes reported.".into()));
    }
    for (ix, c) in changes.reported.iter().enumerate() {
        let label = c
            .label
            .as_deref()
            .map(words::label_words)
            .unwrap_or_else(|| words::field_name(&c.kind));
        // A changed item opens where it lives, as the web's chip does (R1).
        let item = if c.not_found {
            small(format!(
                "{} · {} · not found",
                words::field_name(&c.kind),
                c.id
            ))
            .into_any_element()
        } else if reachable(&c.kind) {
            let (kind, id) = (c.kind.clone(), c.id.clone());
            chip_button(format!("what-reported-{ix}"), label, move |w, cx| {
                crate::shell::agent_panel::open_ref(&kind, &id, w, cx)
            })
        } else {
            chip(&label, &t).into_any_element()
        };
        reported = reported.child(
            div()
                .flex()
                .flex_col()
                .items_start()
                .gap_1()
                .child(item)
                .when(!c.note.is_empty(), |d| d.child(div().child(c.note.clone()))),
        );
    }
    let mut record = div().flex().flex_col().gap_2();
    if changes.record.is_empty() {
        record = record.child(small("No changes recorded.".into()));
    }
    for (ix, r) in changes.record.iter().enumerate() {
        let entity = r.entity_id.clone().unwrap_or_default();
        let label = changes
            .reported
            .iter()
            .find(|c| c.kind == r.entity_type && c.id == entity)
            .and_then(|c| c.label.as_deref())
            .map(words::label_words)
            .unwrap_or_else(|| words::field_name(&r.entity_type));
        let action = r
            .action
            .rsplit('.')
            .next()
            .unwrap_or(&r.action)
            .replace('_', " ");
        // What changed, as the web's Field / Before / After table.
        let mut fields: Vec<[String; 3]> = Vec::new();
        let empty = serde_json::Map::new();
        let before = r.before.as_ref().unwrap_or(&empty);
        let after = r.after.as_ref().unwrap_or(&empty);
        let mut keys: Vec<&String> = before.keys().chain(after.keys()).collect();
        keys.sort();
        keys.dedup();
        for k in keys {
            if before.get(k) != after.get(k) {
                fields.push([
                    words::field_name(k),
                    words::field_value_words(k, before.get(k)),
                    words::field_value_words(k, after.get(k)),
                ]);
            }
        }
        let history = (r.entity_type == "transaction")
            .then(|| r.entity_id.clone())
            .flatten()
            .map(|id| {
                chip_button(
                    format!("what-history-{ix}"),
                    "Transaction history".into(),
                    // The row's History in its account's register (the web's history link).
                    move |w, cx| {
                        crate::shell::agent_panel::open_ref("transaction-history", &id, w, cx)
                    },
                )
            });
        let unreported = r
            .entity_id
            .as_deref()
            .is_some_and(|id| changes.is_unreported(&r.entity_type, id));
        record = record.child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .pb_2()
                .border_b_1()
                .border_color(hsla(t.border))
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(format!("{label} · {action}")),
                        )
                        .when(unreported, |d| d.child(small("not reported".into()))),
                )
                .child(small(time::relative(&r.at, now).unwrap_or_default()))
                .when(!fields.is_empty(), |d| {
                    d.child(change_table(ix, fields, &t))
                })
                .children(history.map(|h| div().flex().child(h)))
                .when_some(r.undo.as_ref(), |d, u| {
                    d.child(small(words::undo_hint(&u.tool)))
                }),
        );
    }
    div()
        .id("what-changed")
        .role(Role::Region)
        .aria_label("Show what changed")
        .flex()
        .flex_col()
        .gap_3()
        .p_3()
        .rounded_md()
        .border_1()
        .border_color(hsla(t.agent))
        .child(small(head))
        .child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(ui::heading("what-reported", 3, format!("What {name} reported")).font_weight(FontWeight::SEMIBOLD))
                .child(reported),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(ui::heading("what-record", 3, "Purser’s record").font_weight(FontWeight::SEMIBOLD))
                .child(small(format!("Everything {name} changed while working on this")))
                .when(changes.overlap, |d| {
                    d.child(small(format!(
                        "{name} worked on other requests at the same time. Some changes here may belong to those requests."
                    )))
                })
                .child(record),
        )
}

/// A record's changed fields: one header row (Field, Before, After) and a row per field, the
/// field's name as the row's header, as the web's table.
fn change_table(ix: usize, rows: Vec<[String; 3]>, t: &Tokens) -> gpui::Stateful<Div> {
    let row = |cells: [String; 3], header: bool| {
        let [field, before, after] = cells;
        div()
            .flex()
            .gap_2()
            .text_xs()
            .when(header, |d| d.text_color(hsla(t.text_secondary)))
            .child(
                div()
                    .w(gpui::relative(0.3))
                    .flex_shrink_0()
                    .font_weight(if header {
                        FontWeight::NORMAL
                    } else {
                        FontWeight::MEDIUM
                    })
                    .child(field),
            )
            .child(div().flex_1().min_w_0().child(before))
            .child(div().flex_1().min_w_0().child(after))
    };
    div()
        .id(("what-fields", ix))
        .role(Role::Table)
        .aria_label("What changed: field, before and after")
        .flex()
        .flex_col()
        .gap_1()
        .child(row(["Field".into(), "Before".into(), "After".into()], true))
        .children(rows.into_iter().map(|r| row(r, false)))
}

/// A muted line of small text with an accessible name.
pub fn note(
    id: impl Into<SharedString>,
    text: impl Into<SharedString>,
    cx: &App,
) -> gpui::Stateful<Div> {
    let t = tokens(cx);
    let text: SharedString = text.into();
    div()
        .id(gpui::ElementId::Name(id.into()))
        .role(Role::Paragraph)
        .aria_label(text.clone())
        .text_sm()
        .text_color(hsla(t.text_secondary))
        .child(text)
}

/// An error line (the server's words).
pub fn error_line(
    id: impl Into<SharedString>,
    text: impl Into<SharedString>,
    cx: &App,
) -> gpui::Stateful<Div> {
    let t = tokens(cx);
    let text: SharedString = text.into();
    div()
        .id(gpui::ElementId::Name(id.into()))
        .role(Role::Alert)
        .aria_label(text.clone())
        .text_sm()
        .text_color(hsla(t.negative))
        .child(text)
}
