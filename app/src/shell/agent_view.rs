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
use gpui_component::Selectable as _;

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
            .font_family("monospace")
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

/// A non-interactive chip: an anchor the question was about.
pub fn anchor_chip(anchor: &ApiAnchor, cx: &App) -> Div {
    let t = tokens(cx);
    chip(&anchor.display(), &t)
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

/// Can a reference chip take the person to its target in this app? Transactions (their row),
/// accounts (their page) and schedules (their form on Bills & income) can; budgets, rules,
/// categories and holdings are not in the beta, so their chips are plain labels (no link to the
/// web app, L9, L40).
pub fn reachable(kind: &str) -> bool {
    matches!(kind, "transaction" | "account" | "schedule")
}

/// A reference chip from an answer. `on_open` focuses the target (its row, or its page).
pub fn ref_chip(
    id: impl Into<SharedString>,
    r: &ResolvedRef,
    on_open: impl Fn(&mut Window, &mut App) + 'static,
    cx: &App,
) -> AnyElement {
    let t = tokens(cx);
    if !reachable(&r.kind) {
        return chip(&r.label, &t).into_any_element();
    }
    ui::button(id, r.label.clone())
        .tooltip(format!("Show {}", r.label))
        // In the panel's scrolled answer: a screen reader's press must reach it out of view (#38).
        .on_press(on_open)
        .into_any_element()
}

/// The Ask / Have it change something switch.
pub fn mode_switch(
    id: &'static str,
    current: Mode,
    on_pick: impl Fn(Mode, &mut Window, &mut App) + Clone + 'static,
) -> gpui::Stateful<Div> {
    div()
        .id(id)
        .role(Role::RadioGroup)
        .aria_label("Request mode")
        .flex()
        .gap_1()
        .children([Mode::Question, Mode::Change].into_iter().map(|m| {
            let pick = on_pick.clone();
            let bid: SharedString = format!(
                "{id}-{}",
                if m == Mode::Question { "ask" } else { "change" }
            )
            .into();
            ui::tagged(
                if m == Mode::Question {
                    "mode-ask"
                } else {
                    "mode-change"
                },
                ui::button(bid, m.switch_label())
                    .selected(m == current)
                    .on_press(move |window, cx| pick(m, window, cx)),
            )
        }))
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
    for c in &changes.reported {
        let label = c
            .label
            .clone()
            .unwrap_or_else(|| words::field_name(&c.kind));
        let label = if c.not_found {
            format!("{} · {} · not found", words::field_name(&c.kind), c.id)
        } else {
            label
        };
        reported = reported.child(
            div()
                .flex()
                .flex_col()
                .child(chip(&label, &t))
                .when(!c.note.is_empty(), |d| d.child(div().child(c.note.clone()))),
        );
    }
    let mut record = div().flex().flex_col().gap_2();
    if changes.record.is_empty() {
        record = record.child(small("No changes recorded.".into()));
    }
    for r in &changes.record {
        let entity = r.entity_id.clone().unwrap_or_default();
        let label = changes
            .reported
            .iter()
            .find(|c| c.kind == r.entity_type && c.id == entity)
            .and_then(|c| c.label.clone())
            .unwrap_or_else(|| words::field_name(&r.entity_type));
        let action = r
            .action
            .rsplit('.')
            .next()
            .unwrap_or(&r.action)
            .replace('_', " ");
        let mut fields: Vec<String> = Vec::new();
        let empty = serde_json::Map::new();
        let before = r.before.as_ref().unwrap_or(&empty);
        let after = r.after.as_ref().unwrap_or(&empty);
        let mut keys: Vec<&String> = before.keys().chain(after.keys()).collect();
        keys.sort();
        keys.dedup();
        for k in keys {
            if before.get(k) != after.get(k) {
                fields.push(format!(
                    "{}: {} → {}",
                    words::field_name(k),
                    words::value_words(before.get(k)),
                    words::value_words(after.get(k))
                ));
            }
        }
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
                .children(fields.into_iter().map(|f| div().text_sm().child(f)))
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
