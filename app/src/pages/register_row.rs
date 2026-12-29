//! A register row's drawing, shared by the account register (`pages/account`) and the search
//! results (`pages/search`): the row's frame and its date, payee and amount cells, drawn from
//! what [`crate::register::rows::view`] says the row shows. Each list adds its own cells (the
//! register its cleared mark, category picker, balance and actions; the search its account).

use crate::agent::store;
use crate::appearance::{Appearance, hsla, tokens};
use crate::kit::sort_head::{Direction, sort_head};
use crate::live::glow::{Glow, Previous};
use crate::pages::bills::widgets::{badge, note, tag, was};
use crate::pages::columns;
use crate::register::order::{Order, SortBy};
use crate::register::rows::{RowView, ScheduleMark, Tag};
use crate::register::views::{SEARCH_EXAMPLES, SEARCH_HELP_LEAD};
use crate::shell::agent_panel;
use crate::ui::{self, PressExt as _};
use gpui::{
    AnyElement, App, Div, Hsla, Pixels, Role, SharedString, Stateful, Window, div, prelude::*, px,
};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::{IconName, Sizable as _};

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

/// A list's header for `column`: a press sorts by it ([`sort_head`]), `{list}-sort-{column}` its
/// pointer path. Plain words where the server cannot sort.
pub fn column_head<T: 'static>(
    list: &str,
    column: SortBy,
    order: Order,
    sorts: bool,
    cx: &gpui::Context<T>,
    press: fn(&mut T, SortBy, &mut gpui::Context<T>),
) -> AnyElement {
    let title = match column {
        SortBy::Cleared => "✓",
        c => c.label(),
    };
    if !sorts {
        return title.into_any_element();
    }
    let sorted = (order.by == column).then_some(if order.ascending {
        Direction::Ascending
    } else {
        Direction::Descending
    });
    let id = format!("{list}-sort-{}", column.key());
    let head = sort_head(id.clone(), title, column.label(), sorted)
        .text_color(hsla(tokens(cx).text_secondary))
        .on_press(ui::pressed(cx, move |this, _, cx| press(this, column, cx)));
    // In a row of its own: the button is as wide as its words, at the cells' edge.
    div().flex().child(tag(id, head)).into_any_element()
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

/// What a fixed label or a tag explains, as the web's `Explainer`: its name, why, and what to do.
pub fn tag_hint(t: &Tag) -> String {
    let mut hint = format!("{}: {}", t.name, t.why);
    if let Some(a) = &t.action {
        hint.push(' ');
        hint.push_str(a);
    }
    hint
}

/// A fixed category label ("Value change", "Starting balance") or a row tag ("Needs review")
/// that explains itself in the web's words (finding A12): on hover, and under it while it holds
/// the keyboard focus (`focus`, its own tab stop, as the schedule icon's, L71). `inner` is what
/// it draws (the label's words, the tag's badge).
pub fn explained(
    selector: String,
    t: &Tag,
    inner: impl IntoElement,
    focus: Option<&gpui::FocusHandle>,
    window: &gpui::Window,
    cx: &App,
) -> AnyElement {
    let hint = tag_hint(t);
    match focus {
        Some(f) => ui::hinted(selector, f, hint, window, cx)
            .role(gpui::Role::Label)
            .aria_label(t.label.clone())
            .min_w_0()
            .child(inner)
            .into_any_element(),
        None => {
            let tip = SharedString::from(hint.clone());
            div()
                .id(SharedString::from(selector.clone()))
                .debug_selector(move || selector.clone())
                .role(gpui::Role::Label)
                .aria_label(t.label.clone())
                .aria_description(hint)
                .min_w_0()
                .tooltip(move |w, cx| {
                    gpui_component::tooltip::Tooltip::new(tip.clone()).build(w, cx)
                })
                .child(inner)
                .into_any_element()
        }
    }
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
/// [`columns::RowWidths`]), and its old value struck through while it glows. A date in the
/// current year drops its year ("Dec 24"; finding T5, §17.4 "Values"); an older one keeps it.
pub fn date_cell(date: &str, previous: &Previous, width: Pixels, probe: Probe, cx: &App) -> Div {
    let t = tokens(cx);
    let this_year = crate::kit::values::ymd(&crate::bills::dates::today()).map_or(0, |(y, _, _)| y);
    let words = SharedString::from(crate::kit::values::date_in_year(date, this_year));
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
/// tooltip, and its card while the icon holds the keyboard focus (S8).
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

/// The schedule icons' tab stops, one per row that shows one, kept across frames (S8): the
/// icon's explainer shows while the icon itself holds the focus, not while its row is selected.
#[derive(Default)]
pub struct IconFocus(std::cell::RefCell<std::collections::HashMap<String, gpui::FocusHandle>>);

impl IconFocus {
    /// The tab stop of the icon keyed `key` (a row's id).
    pub fn handle(&self, key: &str, cx: &mut App) -> gpui::FocusHandle {
        self.0
            .borrow_mut()
            .entry(key.to_string())
            .or_insert_with(|| cx.focus_handle().tab_stop(true))
            .clone()
    }
}

/// The calendar icon before a scheduled row's payee (purser#1485): its explainer under the
/// pointer, and under the icon while the icon holds the keyboard focus (`focus`, a tab stop; S8);
/// a click, Enter or Space opens the schedule on Bills & income (the row's menu has "Open
/// schedule" too).
pub fn schedule_icon(
    selector: String,
    s: &ScheduleMark,
    focus: Option<&gpui::FocusHandle>,
    window: &gpui::Window,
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
    let focused = focus.is_some_and(|f| f.is_focused(window));
    let icon = match focus {
        Some(f) => icon
            .track_focus(f)
            .rounded_sm()
            .border_1()
            .border_color(ui::focus_border(focused, cx)),
        None => icon,
    };
    let icon = ui::on_press(icon, move |window, cx| {
        crate::shell::navigate(
            crate::nav::Route::EditSchedule { id: id.clone() },
            window,
            cx,
        )
    });
    if !focused {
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

/// The agent's pin on a row, a holding or an Overview line: the pin icon in the agent's colour,
/// named for a screen reader and in its tooltip; a press opens the pinned request (O4).
pub fn pin_icon(id: String, about: &str, thread: String, cx: &App) -> Button {
    let id = SharedString::from(id);
    let selector = id.to_string();
    let words = format!("Open agent request about {about}");
    ui::on_press(
        Button::new(gpui::ElementId::Name(id.clone()))
            .icon(
                gpui_component::Icon::new(gpui_kit_assets::IconName::Pin)
                    .xsmall()
                    .text_color(hsla(tokens(cx).agent)),
            )
            .ghost()
            .xsmall()
            .debug_selector(move || selector.clone())
            .accessibility_id(id)
            .accessibility_label(words.clone())
            .tooltip(words),
        move |window, cx| agent_panel::show_thread(Some(thread.clone()), false, window, cx),
    )
}

/// Whether a row's two decisions are drawn as glyphs: a cell of `width` pixels does not hold both
/// in words.
pub fn decisions_as_glyphs(
    decisions: &[crate::register::rows::Decision],
    width: f32,
    window: &Window,
    cx: &App,
) -> bool {
    use crate::kit::table::text_width;
    let words: f32 = decisions
        .iter()
        .map(|d| text_width(d.label(), gpui::rems(0.75), gpui::rems(0.), window, cx))
        .map(|w| f32::from(w.to_pixels(window.rem_size())))
        .sum();
    // A gap before each: the recommendation's words can give way to nothing, their gap stays.
    let gaps = decisions.len() as f32 * f32::from(gpui::rems(0.25).to_pixels(window.rem_size()));
    decisions.len() == 2 && words + gaps > width
}

/// A row's decisions beside its recommendation ("Match", "Not this one") in the Category cell:
/// the recommendation's words give way first (an ellipsis; its preview and spoken name keep them
/// all). In a cell too narrow for both in words ([`decisions_as_glyphs`]) they are a check mark
/// and a cross, named in their tooltip and to a screen reader, so both always show whole (A6).
pub fn decision_button(id: String, dec: crate::register::rows::Decision, glyph: bool) -> Button {
    use crate::kit::controls::{Kind, button, styled};
    let kind = if dec.primary() {
        Kind::Main
    } else {
        Kind::Standard
    };
    if glyph {
        let selector = id.clone();
        let icon = if dec.primary() {
            IconName::Check
        } else {
            IconName::Close
        };
        let tip = match dec.hint() {
            Some(h) => format!("{}: {h}", dec.label()),
            None => dec.label().to_string(),
        };
        return styled(
            Button::new(SharedString::from(id.clone()))
                .accessibility_id(id)
                .accessibility_label(dec.label())
                .debug_selector(move || selector.clone())
                .icon(icon),
            kind,
        )
        .with_size(gpui_component::Size::XSmall)
        .tooltip(tip);
    }
    let b = button(id, dec.label(), kind)
        .with_size(gpui_component::Size::XSmall)
        // It gives nothing up to the words before it: a hair less than its label needs already
        // cuts the label to "Mat…" (issue #112). One alone wider than its cell ends in an ellipsis.
        .min_w_0()
        .max_w_full()
        .flex_shrink_0();
    match dec.hint() {
        Some(h) => b.tooltip(h),
        None => b,
    }
}

/// How much sooner a recommendation's words give way than the decisions after them.
pub const CHIP_SHRINK: f32 = 1000.0;

/// The category column's width in the register and on Transactions, wide and compact: it clips
/// its words, so it keeps fixed pixels (L52); wide holds "Recommended match" and its decisions.
pub fn category_width(compact: bool) -> f32 {
    if compact { 170.0 } else { 260.0 }
}

/// The payee (a transfer by its other account), the schedule's icon, the agent's pin and name,
/// then the second line and the tags. `icon_focus`: the schedule icon's tab stop, whose
/// explainer shows under it while it holds the focus (S8); `tag_focus`: the tags' tab stops, in
/// order (none: their explanations show on hover only).
#[allow(clippy::too_many_arguments)]
pub fn payee_cell(
    ix: usize,
    id: &str,
    v: &RowView,
    previous: &Previous,
    by_agent: bool,
    agent: &SharedString,
    probe: Probe,
    icon_focus: Option<&gpui::FocusHandle>,
    tag_focus: &[gpui::FocusHandle],
    window: &gpui::Window,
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
    for (i, tg) in v.tags.iter().enumerate() {
        tags_line = tags_line.child(explained(
            format!("row-{ix}-tag-{i}"),
            tg,
            tag_badge(tg, cx),
            tag_focus.get(i),
            window,
            cx,
        ));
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
                        icon_focus,
                        window,
                        cx,
                    ))
                })
                .when_some(pin, |d, thread| {
                    d.child(pin_icon(format!("pin-{ix}"), &v.name, thread, cx))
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
                        .font_family(crate::fonts::monospace())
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
