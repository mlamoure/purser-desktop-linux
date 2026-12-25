//! Vesting (the web's `pages/holding/Vesting.tsx`): a holding's equity awards. Three figures
//! (unvested, the next vest, vested so far), then each award with its name, its grant and
//! schedule in words, a bar of its vests, and its vests as a table with their total: each vest's
//! status ("Next · in 81 days"), what was withheld and delivered, its price, and a link to the
//! lot it opened. A fully vested award folds its schedule behind "Show schedule".
use super::render::*;
use super::*;
use crate::kit::controls::{self, Kind as ButtonKind, Tone};
use crate::kit::table::{Align, Column, Row, Table, Width};
use crate::kit::values as v;
use crate::ui::{self, PressExt as _};
use gpui::prelude::FluentBuilder as _;
use gpui::{Div, IntoElement, ParentElement as _, SharedString, Styled as _, div, px, rems};
use holding::{section, tile};
use menus::Entry;
use rust_decimal::Decimal;
use words::{money, muted, s};

/// A decimal the server sent; zero when missing.
fn dec(value: &Value) -> Decimal {
    value
        .as_str()
        .and_then(|s| s.parse().ok())
        .unwrap_or_default()
}

/// The sum of some vests' units, written as shares (a count the table's Total shows; adding
/// the server's own figures, never a money figure).
fn sum(values: impl Iterator<Item = Decimal>) -> String {
    v::units(&values.sum::<Decimal>().to_string())
}

/// A vest's units: what vested when it has, else what is scheduled.
fn vest_units(vest: &Value) -> Decimal {
    if vest["status"] == "vested" && vest["vested_gross"].is_string() {
        dec(&vest["vested_gross"])
    } else {
        dec(&vest["quantity"])
    }
}

fn fully_vested(award: &Value) -> bool {
    dec(&award["vested_quantity"]) == dec(&award["granted_quantity"])
}

impl InvestmentsPage {
    /// The Vesting section: the holding page's (`symbol` given), or every award of the account.
    pub(super) fn vesting_section(
        &self,
        sym: &str,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let currency = self.currency(cx);
        let Some(d) = self.reads.get(data::Read::Awards) else {
            let words = if self.reads.failed(data::Read::Awards).is_some() {
                "Could not load the vesting."
            } else {
                "Loading the vesting…"
            };
            return section("Vesting", None, cx).child(muted(words, cx));
        };
        let awards: Vec<&Value> = rows(&d["awards"])
            .iter()
            .filter(|a| sym.is_empty() || a["symbol"] == sym)
            .collect();
        if awards.is_empty() {
            return section("Vesting", None, cx).child(muted("No equity awards.", cx));
        }
        let mut sub = v::plural(awards.len() as i64, "award", "awards");
        if let Some(day) = d["capture"]["as_of"].as_str() {
            sub.push_str(&format!(" · broker's award list captured {}", v::date(day)));
        }
        sub.push_str(" · unvested units are not in net worth");
        let mut out = section("Vesting", Some(sub), cx);
        let symbols: Vec<String> = if sym.is_empty() {
            let mut all: Vec<String> = awards.iter().map(|a| s(a, "symbol").to_string()).collect();
            all.dedup();
            all
        } else {
            vec![sym.to_string()]
        };
        for symbol_here in symbols {
            let mine: Vec<&Value> = awards
                .iter()
                .copied()
                .filter(|a| a["symbol"] == symbol_here.as_str())
                .collect();
            if sym.is_empty() {
                out = out.child(
                    div()
                        .pt_2()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .child(symbol_here.clone()),
                );
            }
            if let Some(total) = rows(&d["unvested"])
                .iter()
                .find(|u| u["symbol"] == symbol_here.as_str())
            {
                out = out.child(self.vesting_tiles(total, &mine, &currency, cx));
            }
            let mut sorted = mine.clone();
            sorted.sort_by_key(|a| fully_vested(a));
            for award in sorted {
                out = out.child(self.award_schedule(award, &symbol_here, &currency, window, cx));
            }
        }
        out
    }

    fn vesting_tiles(&self, total: &Value, awards: &[&Value], currency: &str, cx: &App) -> Div {
        let show_value = total["value"].is_string()
            && (total["complete"] == true || v::sign(s(total, "units")) > 0);
        let recorded: Vec<&Value> = awards
            .iter()
            .flat_map(|a| rows(&a["vests"]))
            .filter(|v| v["status"] == "vested")
            .collect();
        let vested = sum(awards.iter().map(|a| dec(&a["vested_quantity"])));
        let recorded_units: Decimal = recorded.iter().map(|v| vest_units(v)).sum();
        let all_vested: Decimal = awards.iter().map(|a| dec(&a["vested_quantity"])).sum();
        let unvested = if total["complete"] == false {
            format!("at least {} units", words::shares(&total["units"]))
        } else {
            format!("{} units", words::shares(&total["units"]))
        };
        let next_sub = total["next_vest_units"].as_str().map(|_| {
            let mut s = format!("{} units", words::shares(&total["next_vest_units"]));
            if total["next_vest_value"].is_string() {
                s.push_str(&format!(
                    " ≈ {}",
                    money(&total["next_vest_value"], currency)
                ));
            }
            s
        });
        let delivered = (!recorded.is_empty()).then(|| {
            format!(
                "{}{} delivered as shares, {} withheld for tax",
                if recorded_units < all_vested {
                    "From recorded vests · "
                } else {
                    ""
                },
                sum(recorded.iter().map(|v| dec(&v["vested_net"]))),
                sum(recorded.iter().map(|v| dec(&v["vested_withheld"])))
            )
        });
        div()
            .flex()
            .flex_wrap()
            .gap_3()
            .child(tile(
                "Unvested",
                div().child(unvested),
                show_value.then(|| {
                    format!(
                        "≈ {} at {}",
                        money(&total["value"], currency),
                        money(&total["price"], currency)
                    )
                }),
                cx,
            ))
            .child(tile(
                "Next vest",
                div().child(v::date_opt(total["next_vest_date"].as_str())),
                next_sub,
                cx,
            ))
            .child(tile(
                "Vested so far",
                div().child(format!("{vested} units")),
                delivered,
                cx,
            ))
    }

    /// One award: its name, its grant and schedule, its vests.
    fn award_schedule(
        &self,
        award: &Value,
        sym: &str,
        currency: &str,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let t = crate::appearance::tokens(cx);
        let id = s(award, "id").to_string();
        let vests = rows(&award["vests"]);
        let full = fully_vested(award);
        let expanded = !full || self.holding.schedules.contains(&id);
        let end = vests.last().and_then(|v| v["vest_date"].as_str());
        let mut granted = format!(
            "Granted {} · {} units",
            v::date(s(award, "granted_on")),
            words::shares(&award["granted_quantity"])
        );
        if full {
            granted.push_str(" · fully vested");
            if let Some(e) = end.filter(|_| vests.iter().all(|v| v["status"] == "vested")) {
                granted.push_str(&format!(" {}", v::date(e)));
            }
        } else if let Some(e) = end {
            granted.push_str(&format!(" · schedule through {}", v::date(e)));
        }
        let name = award["plan"].as_str().unwrap_or("Equity award").to_string();
        let path = format!("/awards/{}", segment(&id));
        let mut head = div()
            .flex()
            .flex_wrap()
            .items_start()
            .justify_between()
            .gap_2()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .child(name.clone()),
                            )
                            .child(crate::kit::field::tag(
                                format!("award-rename-{id}"),
                                controls::button(
                                    SharedString::from(format!("award-rename-{id}")),
                                    "Rename…",
                                    ButtonKind::Quiet,
                                )
                                .accessibility_label(format!("Rename {name}"))
                                .on_press(ui::pressed(cx, move |p, w, cx| {
                                    p.choose(Entry::Plan(path.clone()), w, cx)
                                })),
                            )),
                    )
                    .child(div().text_xs().child(muted(granted, cx))),
            );
        if !full {
            let remaining = if award["unvested_known"] == true {
                words::shares(&award["unvested_quantity"])
            } else if v::sign(s(award, "unvested_quantity")) > 0 {
                format!("at least {}", words::shares(&award["unvested_quantity"]))
            } else {
                "unknown".into()
            };
            head = head.child(div().text_xs().child(muted(
                format!(
                    "{} vested · {remaining} to come",
                    words::shares(&award["vested_quantity"])
                ),
                cx,
            )));
        } else if !vests.is_empty() {
            let key = id.clone();
            head = head.child(crate::kit::field::tag(
                format!("award-schedule-{id}"),
                controls::button(
                    SharedString::from(format!("award-schedule-{id}")),
                    if expanded {
                        "Hide schedule"
                    } else {
                        "Show schedule"
                    },
                    ButtonKind::Standard,
                )
                .aria_expanded(expanded)
                .on_press(ui::pressed(cx, move |p, _, cx| {
                    if !p.holding.schedules.remove(&key) {
                        p.holding.schedules.insert(key.clone());
                    }
                    cx.notify();
                })),
            ));
        }
        let mut out = div()
            .flex()
            .flex_col()
            .gap_3()
            .p_3()
            .rounded_lg()
            .border_1()
            .border_color(crate::appearance::hsla(t.border))
            .child(head);
        if !expanded || vests.is_empty() {
            return out;
        }
        // The vests as a bar: vested filled, the next one ringed (decorative; the table says it).
        let next = award["next_vest_date"].as_str();
        let mut progress = div().flex().gap(px(3.));
        for vest in vests {
            let mut seg = div().h(px(8.)).flex_1().rounded_sm();
            seg = if vest["status"] == "vested" {
                seg.bg(crate::appearance::hsla(t.accent))
            } else if vest["status"] == "scheduled" && vest["vest_date"].as_str() == next {
                seg.border_1()
                    .border_color(crate::appearance::hsla(t.accent))
            } else {
                seg.bg(crate::appearance::hsla(t.border))
            };
            progress = progress.child(seg);
        }
        out = out.child(progress);
        // A narrow page leaves out what was withheld and delivered; the figures above say it.
        let roomy = self.page_width(window) >= 52.;
        let priced = self.page_width(window) >= 44.;
        let mut columns = vec![
            Column::date("date", "Vest date"),
            Column::number("units", "Units", rems(5.)),
            Column::new("status", "Status", Width::Fixed(rems(9.5)), Align::Start),
        ];
        if roomy {
            columns.extend([
                Column::number("withheld", "Withheld for tax", rems(8.)),
                Column::number("delivered", "Delivered", rems(6.5)),
            ]);
        }
        if priced {
            columns.push(Column::amount("price", "Price at vest"));
        }
        columns.push(Column::fill("lot", "Lot"));
        let mut list = vec![];
        for (ix, vest) in vests.iter().enumerate() {
            let status = self.vest_status(vest, next, cx);
            let date = v::date(s(vest, "vest_date"));
            let lot = match vest["lot_id"].as_str() {
                Some(lot_id) => {
                    let lot_id = lot_id.to_string();
                    let label = format!("Lot · {sym} · vested {date}");
                    controls::link(
                        SharedString::from(format!("vest-lot-{id}-{ix}")),
                        date.clone(),
                    )
                    .accessibility_label(format!("Open the lot vested {date}"))
                    .on_press(ui::pressed(cx, move |p, w, cx| {
                        if let Some(kind) = agent_panel::take_pick(cx) {
                            if let Some(a) =
                                p.lot_anchor(Some(&json!({"id": lot_id})), label.clone())
                            {
                                agent_panel::ask(kind, vec![a], w, cx);
                            }
                            return;
                        }
                        p.open_lot(lot_id.clone(), w, cx)
                    }))
                    .into_any_element()
                }
                None => muted(v::MISSING, cx),
            };
            list.push(
                Row::item(
                    format!("vest-{ix}"),
                    format!("{date}, {} units", v::units(&vest_units(vest).to_string())),
                )
                .cell(date.clone())
                .cell(v::units(&vest_units(vest).to_string()))
                .cell(status)
                .when(roomy, |r| {
                    r.cell(words::shares(&vest["vested_withheld"]))
                        .cell(words::shares(&vest["vested_net"]))
                })
                .when(priced, |r| r.cell(money(&vest["vested_fmv"], currency)))
                .cell(lot),
            );
        }
        let recorded: Vec<&Value> = vests.iter().filter(|v| v["status"] == "vested").collect();
        let total_units = sum(vests.iter().map(vest_units));
        list.push(
            Row::total(
                format!("vest-total-{id}"),
                format!("Total, {total_units} units"),
            )
            .cell("Total")
            .cell(total_units)
            .cell(div())
            .when(roomy, |r| {
                r.cell(sum(recorded.iter().map(|v| dec(&v["vested_withheld"]))))
                    .cell(sum(recorded.iter().map(|v| dec(&v["vested_net"]))))
            })
            .when(priced, |r| r.cell(div()))
            .cell(div()),
        );
        out.child(
            Table::new(
                SharedString::from(format!("vests-{id}")),
                format!("{name} vest schedule"),
                columns,
            )
            .rows(list)
            .end_width(rems(0.))
            .render(window, cx),
        )
    }

    /// A vest's state in words and colour: Vested, Forfeited, Due, not recorded, or the next
    /// one "Next · in 81 days" (the web's `VestStatus`).
    fn vest_status(&self, vest: &Value, next: Option<&str>, cx: &App) -> gpui::AnyElement {
        let date = s(vest, "vest_date");
        match s(vest, "status") {
            "vested" => controls::state_pill("Vested", Tone::Positive, cx).into_any_element(),
            "forfeited" => controls::state_pill("Forfeited", Tone::Neutral, cx).into_any_element(),
            _ if self.today.is_empty() => div().into_any_element(),
            _ if date <= self.today.as_str() => {
                controls::state_pill("Due, not recorded", Tone::Warning, cx).into_any_element()
            }
            _ if Some(date) == next => {
                let days = words::days_between(&self.today, date).unwrap_or_default();
                controls::state_pill(
                    format!("Next · in {}", v::plural(days, "day", "days")),
                    Tone::Positive,
                    cx,
                )
                .into_any_element()
            }
            _ => div().into_any_element(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_vest_counts_what_vested_else_what_is_scheduled() {
        assert_eq!(
            vest_units(&json!({"status":"vested","vested_gross":"30.0000000000","quantity":"25"})),
            Decimal::from(30)
        );
        assert_eq!(
            vest_units(&json!({"status":"scheduled","quantity":"30.0000000000"})),
            Decimal::from(30)
        );
        assert!(fully_vested(
            &json!({"vested_quantity":"360.0000000000","granted_quantity":"360"})
        ));
        assert_eq!(
            sum([Decimal::from(21), Decimal::new(105, 1)].into_iter()),
            "31.5"
        );
    }
}
