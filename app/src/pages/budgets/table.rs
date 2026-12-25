//! The budget as one table (the web's `LinesTable.tsx`, the drawing P4): Spending, Income and,
//! in month view, Yearly lines; each line in category-tree order with its children indented
//! under it and its "Everything else in …" row; the totals. Per line: its name (with its state
//! pill and notes under it), period, budget (edited in its cell), actual, the budget bar, what
//! is left and the year to date; its ⋯ menu at the row's end.

use super::model::{self, TreeRow};
use super::{BudgetsPage, cell_keys, table_keys};
use crate::appearance::{hsla, tokens};
use crate::charts::draw::budget_bar;
use crate::kit::controls::{self, Kind};
use crate::kit::menu::At;
use crate::kit::table::{Align, Column, Row, Table, Width};
use crate::kit::values;
use crate::pages::spending::shared::{list, money, txt};
use crate::ui::{self, PressExt as _};
use gpui::{AnyElement, Context, IntoElement, Window, div, prelude::*, px, rems};
use gpui_component::Sizable as _;
use serde_json::Value;
use std::rc::Rc;

/// A section of the table: its title, a few words under it, its lines and its total.
struct Section<'a> {
    key: &'static str,
    title: &'static str,
    note: Option<&'static str>,
    lines: Vec<&'a Value>,
    total: Option<(&'static str, &'a Value)>,
}

fn sections<'a>(status: &'a Value, year: bool) -> Vec<Section<'a>> {
    let lines = list(&status["lines"]);
    let spending: Vec<&Value> = lines.iter().filter(|l| l["kind"] != "income").collect();
    let income: Vec<&Value> = lines.iter().filter(|l| l["kind"] == "income").collect();
    let mut out = vec![Section {
        key: "spending",
        title: "Spending",
        note: None,
        total: (!spending.is_empty()).then(|| ("Total spending", &status["totals"]["expense"])),
        lines: spending,
    }];
    if !income.is_empty() {
        out.push(Section {
            key: "income",
            title: "Income",
            note: None,
            total: Some(("Total income", &status["totals"]["income"])),
            lines: income,
        });
    }
    let yearly = list(&status["yearly_lines"]);
    if !year && !yearly.is_empty() {
        out.push(Section {
            key: "yearly",
            title: "Yearly lines",
            note: Some(
                "Judged on the whole year: amounts run from January 1 to the end of this month.",
            ),
            lines: yearly.iter().collect(),
            total: None,
        });
    }
    out
}

/// One row as the table lays it out.
enum Line<'a> {
    Section(&'static str, &'static str, Option<&'static str>),
    Group(String),
    Item(&'a Value, usize),
    Rest(&'a Value, usize),
    Total(&'static str, &'static str, &'a Value),
}

fn lines<'a>(status: &'a Value, year: bool) -> Vec<Line<'a>> {
    let mut out = Vec::new();
    for s in sections(status, year) {
        if s.lines.is_empty() {
            continue;
        }
        out.push(Line::Section(s.key, s.title, s.note));
        let owned: Vec<Value> = s.lines.iter().map(|l| (*l).clone()).collect();
        for r in model::tree_rows(&owned) {
            match r {
                TreeRow::Group(path) => out.push(Line::Group(path)),
                TreeRow::Line(i, d) => out.push(Line::Item(s.lines[i], d)),
                TreeRow::Rest(i, d) => out.push(Line::Rest(s.lines[i], d)),
            }
        }
        if let Some((label, totals)) = s.total {
            out.push(Line::Total(s.key, label, totals));
        }
    }
    out
}

fn key_of(line: &Line) -> Option<String> {
    match line {
        Line::Item(l, _) => Some(txt(l, "category").to_string()),
        Line::Rest(l, _) => Some(format!("rest:{}", txt(l, "category"))),
        _ => None,
    }
}

/// The rows j/k move through, in order: the lines and their "everything else" rows.
pub(super) fn focusable_keys(page: &BudgetsPage) -> Vec<String> {
    lines(page.data.get("status"), page.year)
        .iter()
        .filter_map(key_of)
        .collect()
}

/// What is left: below zero in the negative colour, for spending only (income above plan is
/// good news).
fn left(value: &Value, kind: &str, cx: &gpui::App) -> AnyElement {
    let s = value.as_str().unwrap_or("0");
    let negative = values::sign(s) < 0 && kind != "income";
    div()
        .when(negative, |d| d.text_color(hsla(tokens(cx).negative)))
        .child(values::money(Some(s), "USD"))
        .into_any_element()
}

fn quiet(text: impl Into<String>, cx: &gpui::App) -> AnyElement {
    div()
        .min_w_0()
        .truncate()
        .text_color(hsla(tokens(cx).text_secondary))
        .child(text.into())
        .into_any_element()
}

pub(super) fn render(
    page: &mut BudgetsPage,
    status: &Value,
    w: &mut Window,
    cx: &mut Context<BudgetsPage>,
) -> AnyElement {
    let t = tokens(cx);
    // The columns the table's own width has room for (it shares the window with the sidebar and
    // the agent panel): every column from 60 rem, without Period below it, and without the bar
    // and the year to date below 52 rem.
    let width = f32::from(page.table_width.get()) / f32::from(w.rem_size());
    let wide = width == 0. || width >= 60.;
    let compact = width > 0. && width < 52.;
    let ytd = !page.year && !compact;
    let bars = page.bars();
    let mut columns = vec![Column::fill("category", "Category")];
    if wide {
        columns.push(Column::words("period", "Period", rems(7.)));
    }
    columns.push(Column::amount("budget", "Budget"));
    columns.push(Column::amount("actual", "Actual"));
    if !compact {
        columns.push(Column::new("bar", "", Width::Fixed(rems(9.)), Align::Start));
    }
    columns.push(Column::amount("left", "Left"));
    if ytd {
        columns.push(Column::number("ytd", "Year to date", rems(9.)));
    }
    let start = txt(status, "start").to_string();
    let end = txt(status, "end").to_string();
    let laid = lines(status, page.year);
    let focused_key = page.focused.clone();
    let mut focused_ix = None;
    let mut rows = Vec::new();
    for (ix, line) in laid.iter().enumerate() {
        if key_of(line).is_some() && key_of(line) == focused_key {
            focused_ix = Some(ix);
        }
        let row = match line {
            Line::Section(key, title, note) => {
                let mut cell = div()
                    .flex()
                    .flex_col()
                    .w_full()
                    .min_w_0()
                    .child(title.to_string());
                if let Some(n) = note {
                    cell = cell.child(
                        div()
                            .text_xs()
                            .font_weight(gpui::FontWeight::NORMAL)
                            .text_color(hsla(t.text_secondary))
                            .w_full()
                            .whitespace_normal()
                            .child(n.to_string()),
                    );
                }
                Row::group(format!("section-{key}"), title.to_string()).cell(cell)
            }
            Line::Group(path) => {
                let name = page.name(path);
                Row::item(format!("group-{path}"), name.clone()).cell(
                    div()
                        .text_xs()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(hsla(t.text_secondary))
                        .child(name.to_uppercase()),
                )
            }
            Line::Total(key, label, totals) => {
                let kind = if *key == "income" {
                    "income"
                } else {
                    "expense"
                };
                let mut r = Row::total(
                    format!("total-{key}"),
                    format!(
                        "{label}, budget {}, actual {}, left {}",
                        money(&totals["budget"]),
                        money(&totals["actual"]),
                        money(&totals["left"])
                    ),
                )
                .cell(label.to_string());
                if wide {
                    r = r.cell(div());
                }
                r = r
                    .cell(money(&totals["budget"]))
                    .cell(money(&totals["actual"]));
                if !compact {
                    r = r.cell(div());
                }
                r = r.cell(left(&totals["left"], kind, cx));
                if ytd {
                    r = r.cell(div());
                }
                r
            }
            Line::Rest(l, depth) => {
                let category = txt(l, "category").to_string();
                let rest = &l["everything_else"];
                let name = format!("Everything else in {}", page.name(&category));
                let k2 = format!("rest:{category}");
                let mut r = Row::item(
                    format!("rest-{category}"),
                    format!(
                        "{name}, budget {}, actual {}, left {}",
                        money(&rest["budget"]),
                        money(&rest["actual"]),
                        money(&rest["variance"])
                    ),
                )
                .depth(*depth)
                .cell(quiet(name, cx));
                if wide {
                    r = r.cell(div());
                }
                r = r
                    .cell(quiet(money(&rest["budget"]), cx))
                    .cell(quiet(money(&rest["actual"]), cx));
                if !compact {
                    r = r.cell(div());
                }
                r = r.cell(left(&rest["variance"], txt(l, "kind"), cx));
                if ytd {
                    r = r.cell(div());
                }
                r.on_press(Rc::new(ui::pressed(
                    cx,
                    move |p: &mut BudgetsPage, w, cx| {
                        p.focused = Some(k2.clone());
                        p.editing = None;
                        w.focus(&p.table_focus, cx);
                        cx.notify();
                    },
                )))
            }
            Line::Item(l, depth) => line_row(
                page,
                l,
                *depth,
                &start,
                &end,
                (wide, compact),
                ytd,
                &bars,
                cx,
            ),
        };
        rows.push(row);
    }
    let el = Table::new("budget-lines", "Budget lines", columns)
        .rows(rows)
        .focused(focused_ix)
        .track_focus(&page.table_focus)
        .end_width(rems(2.5))
        .empty("No lines for this period yet. Add a category to start.")
        .render(w, cx);
    // Measure the table as it is drawn; a width that crosses a step draws it again.
    let measured = page.table_width.clone();
    let this = cx.entity().downgrade();
    let steps = |w: f32| (w >= 60., w >= 52.);
    div()
        .relative()
        .child(table_keys(el, cx))
        .child(
            gpui::canvas(
                move |b, window, cx| {
                    let rem = f32::from(window.rem_size());
                    let was = measured.replace(b.size.width);
                    if steps(f32::from(was) / rem) != steps(f32::from(b.size.width) / rem) {
                        let this = this.clone();
                        cx.defer(move |cx| {
                            this.update(cx, |_, cx| cx.notify()).ok();
                        });
                    }
                },
                |_, _, _, _| {},
            )
            .absolute()
            .size_full(),
        )
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn line_row(
    page: &BudgetsPage,
    l: &Value,
    depth: usize,
    start: &str,
    end: &str,
    (wide, compact): (bool, bool),
    ytd: bool,
    bars: &std::collections::HashMap<
        String,
        (
            crate::charts::read::BudgetBar,
            crate::charts::geometry::BudgetShape,
        ),
    >,
    cx: &mut Context<BudgetsPage>,
) -> Row {
    let t = tokens(cx);
    let category = txt(l, "category").to_string();
    let kind = txt(l, "kind").to_string();
    let name = page.name(&category);
    let own = page.own_line(&category);
    let seasonal = own
        .as_ref()
        .is_some_and(|o| !o["month_amounts"].is_null() && l["period"] == "monthly");
    let period = format!(
        "{}{}",
        model::period_words(txt(l, "period")),
        if seasonal { " · seasonal" } else { "" }
    );
    let state = model::state_label(l);
    let notes = model::line_notes(l, start, end, &page.namer());
    let editable = page.editable(&category).is_some();
    let editing = page.editing.as_ref().filter(|e| e.category == category);
    let mut spoken = format!(
        "{name}, {period}, budget {}, actual {}, left {}",
        money(&l["budget"]),
        money(&l["actual"]),
        money(&l["left"])
    );
    if let Some((words, _)) = state {
        spoken.push_str(&format!(", {words}"));
    }
    if let Some(parent) = l["parent"].as_str() {
        spoken.push_str(&format!(", part of {}", page.name(parent)));
    }

    // The name, its state and its notes.
    let mut first = div().flex().flex_col().min_w_0().child(
        div()
            .flex()
            .items_center()
            .gap_2()
            .min_w_0()
            .child(div().min_w(rems(4.)).truncate().child(name.clone()))
            .children(state.map(|(words, tone)| controls::state_pill(words, tone, cx))),
    );
    for n in notes {
        first = first.child(
            div()
                .text_xs()
                .text_color(hsla(t.text_secondary))
                .truncate()
                .child(n),
        );
    }

    // The budget: its amount (a button that edits it), or the field while it is edited.
    let budget: AnyElement = match editing {
        Some(e) => {
            let field = div()
                .flex()
                .flex_col()
                .items_end()
                .child(
                    div().w(rems(7.)).child(
                        gpui_component::input::Input::new(&e.input)
                            .aria_label(format!(
                                "{} budget for {name}",
                                model::period_words(txt(l, "period"))
                            ))
                            .small(),
                    ),
                )
                .children(e.error.clone().map(|err| {
                    div()
                        .id("budget-cell-error")
                        .role(gpui::Role::Alert)
                        .aria_label(err.clone())
                        .text_xs()
                        .whitespace_normal()
                        .text_color(hsla(t.negative))
                        .child(err)
                }));
            cell_keys(field, cx).into_any_element()
        }
        None if editable => {
            let c = category.clone();
            crate::kit::field::tag(
                format!("budget-amount-{category}"),
                controls::button(
                    format!("budget-amount-{category}"),
                    money(&l["budget"]),
                    Kind::Quiet,
                )
                .accessibility_label(format!(
                    "Edit the budget for {name}: {}",
                    money(&l["budget"])
                ))
                .tooltip("Edit the amount (Enter)")
                .on_press(ui::pressed(cx, move |p: &mut BudgetsPage, w, cx| {
                    p.start_edit(Some(c.clone()), w, cx)
                })),
            )
            .into_any_element()
        }
        None => div().child(money(&l["budget"])).into_any_element(),
    };

    let mut r = Row::item(format!("line-{category}"), spoken)
        .depth(depth)
        .cell(first);
    if wide {
        r = r.cell(quiet(period, cx));
    }
    r = r.cell(budget).cell(money(&l["actual"]));
    if !compact {
        r = r.cell(match bars.get(&category) {
            Some((bar, shape)) => div()
                .w_full()
                .py(px(6.))
                .child(budget_bar(bar, shape, cx))
                .into_any_element(),
            None => div().into_any_element(),
        });
    }
    let left_cell = div()
        .flex()
        .flex_col()
        .items_end()
        .child(left(&l["left"], &kind, cx))
        .children(l["per_day"].as_str().map(|pd| {
            div()
                .text_xs()
                .text_color(hsla(t.text_secondary))
                .child(format!("{} a day", values::money(Some(pd), "USD")))
        }));
    r = r.cell(left_cell);
    if ytd {
        r = r.cell(match model::ytd_label(l) {
            Some((words, over)) => div()
                .text_sm()
                .text_color(hsla(if over { t.negative } else { t.text_secondary }))
                .child(words)
                .into_any_element(),
            None => div().into_any_element(),
        });
    }

    // The ⋯ at the row's end, and where it was drawn (its menu opens under it).
    let bounds = page.bounds.clone();
    let slot = format!("line:{category}");
    let (c_menu, c_press, c_right) = (category.clone(), category.clone(), category.clone());
    let more = div()
        .relative()
        .child(
            controls::button(format!("budget-more-{category}"), "⋯", Kind::Quiet)
                .accessibility_label(format!("More actions for {name}"))
                .on_press(ui::pressed(cx, move |p: &mut BudgetsPage, w, cx| {
                    p.open_line_menu(c_menu.clone(), None, w, cx)
                })),
        )
        .child(
            gpui::canvas(
                move |b, _, _| {
                    bounds.borrow_mut().insert(slot.clone(), b);
                },
                |_, _, _, _| {},
            )
            .absolute()
            .size_full(),
        );
    let this = cx.entity().downgrade();
    r.end(more)
        .on_press(Rc::new(ui::pressed(
            cx,
            move |p: &mut BudgetsPage, w, cx| {
                p.focused = Some(c_press.clone());
                if p.editing.as_ref().is_some_and(|e| e.category != c_press) {
                    p.editing = None;
                }
                if p.editing.is_none() {
                    w.focus(&p.table_focus, cx);
                }
                cx.notify();
            },
        )))
        .on_menu(Rc::new(move |at, w, cx| {
            let c = c_right.clone();
            this.update(cx, |p, cx| {
                w.focus(&p.table_focus, cx);
                p.open_line_menu(c, Some(At::Pointer(at)), w, cx)
            })
            .ok();
        }))
}
