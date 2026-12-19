//! A register row's drawing, shared by the account register (`pages/account`) and the search
//! results (`pages/search`): the row's frame and its date, payee and amount cells, drawn from
//! what [`crate::register::rows::view`] says the row shows. Each list adds its own cells (the
//! register its cleared mark, category picker, balance and actions; the search its account).

use crate::agent::store;
use crate::appearance::{Appearance, hsla, tokens};
use crate::live::glow::{Glow, Previous};
use crate::pages::bills::widgets::{badge, note, was};
use crate::pages::columns;
use crate::register::rows::{RowView, ScheduleMark, Tag};
use crate::register::views::{SEARCH_EXAMPLES, SEARCH_HELP_LEAD};
use crate::shell::agent_panel;
use crate::ui;
use gpui::{AnyElement, App, Div, Hsla, Pixels, Role, SharedString, Stateful, div, prelude::*, px};
use gpui_component::Sizable as _;

/// A register row's height: two lines (the name, then its second line, tags or decisions).
pub const ROW_HEIGHT: f32 = 48.0;
/// The payee column's least width. The date and amount columns are measured from the UI font
/// ([`columns::RowWidths`], L52).
pub const PAYEE_MIN: f32 = 120.0;

/// Which row of which list reports its cells to the desktop suite ([`columns::probe`]); `None`
/// in normal use.
pub type Probe = Option<(&'static str, usize)>;

/// `Probe` for row `ix` of `list`: set only while the event report is on, for the first rows.
pub fn probe_for(list: &'static str, ix: usize, cx: &App) -> Probe {
    columns::probing(ix, cx).then_some((list, ix))
}

/// The row's own probe, its last child, which reports the row's cells ([`columns::row_probe`]).
pub fn row_probe(p: Probe, id: &str) -> Option<AnyElement> {
    p.map(|(list, ix)| {
        columns::row_probe(list, ix, SharedString::from(id.to_string())).into_any_element()
    })
}

/// A cell's probe, when the row reports.
pub fn probe_el(p: Probe, cell: &'static str, text: Option<SharedString>) -> Option<AnyElement> {
    p.map(|(list, ix)| columns::probe(list, ix, cell, text).into_any_element())
}

/// A tag in the row's quiet colour (a warning in the warning colour).
pub fn tag_badge(t: &Tag, cx: &App) -> Div {
    let tk = tokens(cx);
    badge(
        t.label.clone(),
        if t.warning {
            tk.warning
        } else {
            tk.text_secondary
        },
        cx,
    )
}

/// The row's frame: an option of its list box, one height, its place in the list.
pub fn frame(
    id: &'static str,
    ix: usize,
    n: usize,
    selected: bool,
    compact: bool,
    cx: &App,
) -> Stateful<Div> {
    let t = tokens(cx);
    div()
        .id((id, ix))
        .role(Role::ListBoxOption)
        .aria_position_in_set(ix + 1)
        .aria_size_of_set(n)
        .aria_selected(selected)
        .when(selected, |d| d.aria_active_descendant())
        .h(px(ROW_HEIGHT))
        .w_full()
        .px_3()
        .flex()
        .items_center()
        .when(compact, |d| d.gap_1())
        .when(!compact, |d| d.gap_2())
        .border_b_1()
        .border_color(hsla(t.border))
}

/// A row still loading.
pub fn loading(row: Stateful<Div>, ix: usize, n: usize, cx: &App) -> Stateful<Div> {
    row.aria_label(format!("Row {} of {n}, loading", ix + 1))
        .child(note("Loading…", cx))
}

/// The glow's tint over the row: fading with its strength, steady with reduced motion.
pub fn tint(glow: Option<(&Glow, f32)>, cx: &App) -> Option<Hsla> {
    let t = tokens(cx);
    let reduced_motion = Appearance::global(cx).reduced_motion;
    glow.map(|(_, strength)| {
        hsla(t.accent).opacity(if reduced_motion {
            0.22
        } else {
            0.10 + 0.30 * strength
        })
    })
}

/// The date on one line in a column as wide as the widest date in the UI font (`width`, from
/// [`columns::RowWidths`]), and its old value struck through while it glows.
pub fn date_cell(date: &str, previous: &Previous, width: Pixels, probe: Probe, cx: &App) -> Div {
    let t = tokens(cx);
    let words = SharedString::from(crate::bills::dates::format_date(Some(date)));
    div()
        .w(width)
        .flex_shrink_0()
        .flex()
        .flex_col()
        .overflow_hidden()
        .text_sm()
        .text_color(hsla(t.text_secondary))
        .child(
            div()
                .relative()
                .whitespace_nowrap()
                .child(words.clone())
                .children(probe_el(probe, "date", Some(words))),
        )
        .children(was(
            previous
                .date
                .as_deref()
                .map(|d| crate::bills::dates::format_date(Some(d)))
                .as_deref(),
            cx,
        ))
}

/// The schedule icon's explainer (purser#1485): what the schedule is and how often, what the
/// row is to it (or that the person edited the occurrence), and what a press does. The icon's
/// tooltip, and its card while the row holds the keyboard focus.
pub fn schedule_explainer(s: &ScheduleMark, cx: &App) -> Div {
    let t = tokens(cx);
    div()
        .max_w(px(320.0))
        .flex()
        .flex_col()
        .gap_1()
        .text_sm()
        .child(
            div()
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .child(s.title.clone()),
        )
        .child(div().text_color(hsla(t.text)).child(s.body))
        .child(
            div()
                .text_xs()
                .text_color(hsla(t.text_secondary))
                .child(ScheduleMark::ACTION),
        )
}

/// The calendar icon before a scheduled row's payee (purser#1485): its explainer under the
/// pointer, and, with `focus_card`, under the icon while the row holds the keyboard focus; a
/// click opens the schedule on Bills & income (the row's menu has "Open schedule" too).
pub fn schedule_icon(
    selector: String,
    s: &ScheduleMark,
    focus_card: bool,
    cx: &App,
) -> Stateful<Div> {
    let t = tokens(cx);
    let tip = s.clone();
    let id = s.id.clone();
    let icon = div()
        .id(SharedString::from(selector.clone()))
        .debug_selector({
            let selector = selector.clone();
            move || selector.clone()
        })
        .aria_label(s.name.clone())
        .relative()
        .flex_shrink_0()
        .cursor_pointer()
        .text_color(hsla(t.accent))
        .tooltip(move |w, cx| {
            let tip = tip.clone();
            gpui_component::tooltip::Tooltip::element(move |_, cx| schedule_explainer(&tip, cx))
                .build(w, cx)
        })
        .child(gpui_component::Icon::new(gpui_kit_assets::IconName::CalendarClock).small());
    let icon = ui::on_press(icon, move |window, cx| {
        crate::shell::navigate(
            crate::nav::Route::EditSchedule { id: id.clone() },
            window,
            cx,
        )
    });
    if !focus_card {
        return icon;
    }
    let s = s.clone();
    let name = format!("{selector}-card");
    icon.child(
        div().absolute().top_full().left_0().child(
            gpui::deferred(
                gpui::anchored().snap_to_window().child(
                    div()
                        .debug_selector(move || name.clone())
                        .mt_1()
                        .px_3()
                        .py_2()
                        .rounded_md()
                        .border_1()
                        .border_color(hsla(t.border))
                        .bg(hsla(t.raised))
                        .shadow_md()
                        .child(schedule_explainer(&s, cx)),
                ),
            )
            .with_priority(2),
        ),
    )
}

/// The payee (a transfer by its other account), the schedule's icon, the agent's pin and name,
/// then the second line and the tags. `focus_card`: the row holds the keyboard focus and shows
/// no other card, so the schedule icon's explainer shows under it.
#[allow(clippy::too_many_arguments)]
pub fn payee_cell(
    ix: usize,
    id: &str,
    v: &RowView,
    previous: &Previous,
    by_agent: bool,
    agent: &SharedString,
    probe: Probe,
    focus_card: bool,
    cx: &App,
) -> Div {
    let t = tokens(cx);
    let pin = store::global(cx).and_then(|s| s.read(cx).pins.get(id).cloned());
    let mut tags_line = div()
        .flex()
        .items_center()
        .gap_1()
        .min_w_0()
        .overflow_hidden()
        .text_xs()
        .text_color(hsla(t.text_secondary));
    if let Some(s) = &v.second_line {
        tags_line = tags_line.child(div().truncate().child(s.clone()));
    }
    for tg in &v.tags {
        tags_line = tags_line.child(tag_badge(tg, cx));
    }
    div()
        .flex_1()
        .min_w(px(PAYEE_MIN))
        .relative()
        .flex()
        .flex_col()
        .children(probe_el(probe, "payee", None))
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .min_w_0()
                .when_some(v.schedule.as_ref(), |d, s| {
                    d.child(schedule_icon(
                        format!("row-{ix}-schedule"),
                        s,
                        focus_card,
                        cx,
                    ))
                })
                .when_some(pin, |d, thread| {
                    let payee = v.name.clone();
                    d.child(
                        ui::button(SharedString::from(format!("pin-{ix}")), "Pinned")
                            .accessibility_label(format!("Open agent request about {payee}"))
                            .on_click(move |_, window, cx| {
                                agent_panel::show_thread(Some(thread.clone()), false, window, cx)
                            }),
                    )
                })
                .children(was(previous.payee.as_deref(), cx))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .child(v.name.clone()),
                )
                .when(by_agent, |d| {
                    d.child(
                        div()
                            .flex_shrink_0()
                            .px_1()
                            .text_xs()
                            .rounded_sm()
                            .border_1()
                            .border_color(hsla(t.agent))
                            .text_color(hsla(t.agent))
                            .child(agent.clone()),
                    )
                }),
        )
        .child(tags_line)
}

/// The amount (money in green with its sign) on one line, its old value while it glows, and
/// "was …" under a voided row's zero. The column is `width` wide (from [`columns::RowWidths`]:
/// six figures in the UI font) and grows for a larger amount rather than drawing over its
/// neighbour (the payee gives the room).
pub fn amount_cell(v: &RowView, previous: &Previous, width: Pixels, probe: Probe, cx: &App) -> Div {
    let t = tokens(cx);
    let colour = if v.credit { t.positive } else { t.text };
    div()
        .min_w(width)
        .flex_shrink_0()
        .flex()
        .flex_col()
        .items_end()
        .child(
            div()
                .relative()
                .whitespace_nowrap()
                .text_base()
                .text_color(hsla(colour))
                .font_weight(gpui::FontWeight::MEDIUM)
                .child(v.amount.clone())
                .children(probe_el(probe, "amount", Some(v.amount.clone().into()))),
        )
        .children(was(
            previous.amount.as_ref().map(|a| a.display()).as_deref(),
            cx,
        ))
        .when_some(v.was.clone(), |d, w| d.child(note(w, cx).text_xs()))
}

/// The search syntax the "?" button beside a search field shows (the web's `SearchHelp`).
pub fn search_help(cx: &App) -> AnyElement {
    let t = tokens(cx);
    let mut list = div()
        .id("search-help-list")
        .debug_selector(|| "search-help-list".to_string())
        .role(Role::List)
        .aria_label("Search syntax")
        .flex()
        .flex_col()
        .gap_1();
    for (i, (example, meaning)) in SEARCH_EXAMPLES.iter().enumerate() {
        list = list.child(
            div()
                .id(("search-example", i))
                .role(Role::ListItem)
                .aria_label(format!("{example}: {meaning}"))
                .flex()
                .gap_3()
                .text_sm()
                .child(
                    div()
                        .w(px(150.0))
                        .font_family("monospace")
                        .text_color(hsla(t.text))
                        .child(*example),
                )
                .child(div().text_color(hsla(t.text_secondary)).child(*meaning)),
        );
    }
    div()
        .p_3()
        .rounded_md()
        .border_1()
        .border_color(hsla(t.border))
        .bg(hsla(t.raised))
        .flex()
        .flex_col()
        .gap_2()
        .child(note(SEARCH_HELP_LEAD, cx))
        .child(list)
        .into_any_element()
}
