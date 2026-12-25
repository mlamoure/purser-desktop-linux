//! A property's cards on its account page (DESIGN.md §5, P2; issue #81, L92), from the web's
//! `components/AssetPanel.tsx` and `EquityCard.tsx`:
//!
//! - **Asset**: its facts (kind, acquired, the value last stated with its reminder and the
//!   stale-value warning, money put in and the gain, its equity), Record value (the page's
//!   main action), Change value…, Edit details…, Sell or dispose…, and the loans it secures
//!   with link and unlink.
//! - **Equity**: what the asset is worth less what its loans owe, the share you own, the chart
//!   from the chart kit (`charts::equity`) and what the equity was built from.
//!
//! Every figure is the server's; the words are the web's.

use super::cards::Cards;
use super::loan::{card, facts, heading};
use super::options::{ASSET_KINDS, Task};
use crate::appearance::{hsla, tokens};
use crate::kit::controls::{self, Kind as ButtonKind};
use crate::kit::field::tag;
use crate::kit::table::{Column, Row, Table};
use crate::kit::values as v;
use crate::nav::Route;
use crate::ui::{self, PressExt as _};
use gpui::{AnyElement, Context, IntoElement, Role, Window, div, prelude::*, rems};
use gpui_component::Disableable as _;
use serde_json::Value;

/// The asset's facts, line by line, in the web's words (`AssetPanel`).
pub fn asset_facts(d: &Value) -> Vec<String> {
    let currency = d["currency"].as_str().unwrap_or("USD");
    let a = &d["asset"];
    let mut lines = vec![];
    let mut first = v::choice(ASSET_KINDS, a["kind"].as_str().or(Some("other")));
    if let Some(on) = a["acquired_on"].as_str() {
        first.push_str(&format!(" · acquired {}", v::date(on)));
    }
    lines.push(first);
    if let Some(desc) = a["description"].as_str().filter(|s| !s.is_empty()) {
        lines.push(desc.to_string());
    }
    let mut stated = match a["last_valued"].as_str() {
        Some(on) => format!("Value last stated {}", v::date(on)),
        None => "No value recorded yet".into(),
    };
    if let Some(n) = a["revalue_after_days"].as_u64().filter(|n| *n > 0) {
        stated.push_str(&format!(" · reminder after {n} days"));
    }
    lines.push(stated);
    if let (Some(put_in), Some(gain)) = (a["money_put_in"].as_str(), a["gain"].as_str()) {
        lines.push(format!(
            "Money put in {} · {} {}",
            v::money(Some(put_in), currency),
            if v::sign(gain) < 0 { "Loss" } else { "Gain" },
            v::money_signed(gain, currency)
        ));
    }
    lines
}

/// The stale-value warning (the web's), when the server says the value is stale.
pub fn stale_warning(d: &Value) -> Option<String> {
    (d["asset"]["stale"] == true).then(|| {
        format!(
            "This value is older than {} days. Record a new one.",
            d["asset"]["revalue_after_days"]
        )
    })
}

/// "Equity $177,795.65 (value less the loan it secures)", when the asset secures a loan.
pub fn equity_line(d: &Value) -> Option<(String, String)> {
    let n = d["secured_loan_ids"].as_array().map_or(0, Vec::len);
    let equity = d["equity"].as_str()?;
    (n > 0).then(|| {
        (
            v::money(Some(equity), d["currency"].as_str().unwrap_or("USD")),
            format!(
                "(value less {} it secures)",
                if n == 1 { "the loan" } else { "the loans" }
            ),
        )
    })
}

/// The Equity card's sentence: "Value $462,500.00 less Mortgage $284,704.35".
pub fn equity_sentence(e: &Value, accounts: &Value) -> String {
    let currency = e["currency"].as_str().unwrap_or("USD");
    let name = |id: &str| {
        accounts
            .as_array()
            .into_iter()
            .flatten()
            .find(|a| a["id"] == id)
            .and_then(|a| a["name"].as_str())
            .unwrap_or("Secured loan")
            .to_string()
    };
    let mut s = format!("Value {}", v::money(e["value"].as_str(), currency));
    for (i, l) in e["loans"].as_array().into_iter().flatten().enumerate() {
        s.push_str(if i == 0 && !e["owed"].is_null() {
            " less "
        } else {
            " · "
        });
        s.push_str(&format!(
            "{} {}",
            name(l["account_id"].as_str().unwrap_or_default()),
            v::money(
                l["owed"].as_str(),
                l["currency"].as_str().unwrap_or(currency)
            )
        ));
    }
    s
}

/// What the equity was built from (the web's "Built from"): label and amount; the last row is
/// the total.
pub fn built_from(e: &Value) -> Vec<(&'static str, String)> {
    let currency = e["currency"].as_str().unwrap_or("USD");
    let b = &e["breakdown"];
    if !b.is_object() {
        return vec![];
    }
    vec![
        (
            "Down payment",
            v::money(b["down_payment"].as_str(), currency),
        ),
        (
            "Principal paid down",
            v::money(b["principal_paid_down"].as_str(), currency),
        ),
        (
            "Change in value",
            v::money_signed(b["change_in_value"].as_str().unwrap_or("0"), currency),
        ),
        (
            "Improvements (money put in)",
            v::money(b["improvements"].as_str(), currency),
        ),
        ("Equity today", v::money(e["equity"].as_str(), currency)),
    ]
}

/// Under the equity chart: what lies past today (the web's `futureNote`).
pub fn future_note(e: &Value) -> Option<String> {
    let series = e["series"].as_array()?;
    let last = series.last()?;
    let as_of = e["as_of"].as_str()?;
    if last["date"].as_str()? <= as_of {
        return None;
    }
    let today = series.iter().find(|p| p["date"] == as_of).unwrap_or(last);
    let booked = series
        .iter()
        .any(|p| p["date"].as_str().is_some_and(|d| d > as_of) && p["value"] != today["value"]);
    let held = last["value"]
        .as_str()
        .and_then(crate::charts::read::Money::parse)
        .map(|m| crate::charts::words::whole(&m, e["currency"].as_str().unwrap_or("USD")))
        .unwrap_or_default();
    let mut parts = vec![];
    if e["follows_schedule"] == true {
        parts.push("your schedule".to_string());
    }
    if e["holds_owed"] == true {
        parts.push("loans without terms held at today's owed balance".into());
    }
    if booked {
        parts.push("booked value changes".into());
    }
    parts.push(format!(
        "value {}held at {held}",
        if booked { "then " } else { "" }
    ));
    Some(format!("Lighter after today: {}", parts.join(", ")))
}

impl Cards {
    pub(super) fn property_cards(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let t = tokens(cx);
        let d = self.detail.clone();
        let closed = !d["closed_at"].is_null();
        let mut asset = card("asset-card", "Asset", cx);
        let lines = asset_facts(&d);
        let mut items: Vec<AnyElement> = lines
            .iter()
            .enumerate()
            .map(|(i, l)| {
                div()
                    .id(("asset-fact", i))
                    .role(Role::ListItem)
                    .when(i == 0, |d| d.font_weight(gpui::FontWeight::MEDIUM))
                    .when(i > 0, |d| d.text_color(hsla(t.text_secondary)))
                    .child(l.clone())
                    .into_any_element()
            })
            .collect();
        if let Some(w) = stale_warning(&d) {
            items.push(
                div()
                    .id("asset-stale")
                    .role(Role::Note)
                    .aria_label(w.clone())
                    .text_color(hsla(t.warning))
                    .child(w)
                    .into_any_element(),
            );
        }
        if let Some((amount, words)) = equity_line(&d) {
            items.push(
                div()
                    .flex()
                    .gap_1()
                    .child("Equity")
                    .child(div().font_weight(gpui::FontWeight::SEMIBOLD).child(amount))
                    .child(div().text_color(hsla(t.text_secondary)).child(words))
                    .into_any_element(),
            );
        }
        asset = asset.child(
            div()
                .id("asset-facts")
                .role(Role::List)
                .flex()
                .flex_col()
                .gap_1()
                .text_sm()
                .children(items),
        );
        if !closed {
            let button = |id: &'static str, label: &'static str, task: Task| {
                tag(
                    id,
                    controls::button(id, label, ButtonKind::Standard)
                        .on_press(ui::pressed(cx, move |this: &mut Self, w, cx| {
                            this.start(task, w, cx)
                        })),
                )
            };
            asset = asset.child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(tag(
                        "asset-record",
                        controls::command(
                            "asset-record",
                            "Record value…",
                            crate::commands::CommandId::RecordBalance,
                            ButtonKind::Main,
                        )
                        .on_press(ui::pressed(cx, |this: &mut Self, w, cx| {
                            this.start(Task::Record, w, cx)
                        })),
                    ))
                    .child(button("asset-change", "Change value…", Task::Change))
                    .child(button("asset-details", "Edit details…", Task::AssetDetails))
                    .child(button("asset-dispose", "Sell or dispose…", Task::Dispose)),
            );
        }
        asset = asset.children(self.said_line(cx));
        asset = asset.children(self.secured_loans(cx));
        let mut out = vec![asset.into_any_element()];
        if let Some(e) = self.equity_card(window, cx) {
            out.push(e);
        }
        out
    }

    /// The loans this asset secures, with link and unlink (the web's `SecuredLoans`).
    fn secured_loans(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = tokens(cx);
        let loans: Vec<&Value> = self
            .accounts
            .as_array()
            .into_iter()
            .flatten()
            .filter(|a| a["type"] == "loan")
            .collect();
        let linked: Vec<&Value> = loans
            .iter()
            .copied()
            .filter(|l| l["secured_by_id"] == self.detail["id"])
            .collect();
        let free = loans.iter().any(|l| l["secured_by_id"].is_null());
        if linked.is_empty() && !free {
            return None;
        }
        let closed = !self.detail["closed_at"].is_null();
        let mut section = div()
            .id("asset-loans")
            .role(Role::Group)
            .aria_label("Loans secured by this asset")
            .flex()
            .flex_col()
            .gap_2()
            .pt_3()
            .border_t_1()
            .border_color(hsla(t.border))
            .text_sm()
            .child(
                div()
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .child("Loans secured by this asset"),
            );
        if linked.is_empty() {
            section = section.child(
                div()
                    .text_color(hsla(t.text_secondary))
                    .child("None linked."),
            );
        }
        for (i, l) in linked.iter().enumerate() {
            let id = l["id"].as_str().unwrap_or_default().to_string();
            let name = l["name"].as_str().unwrap_or_default().to_string();
            let balance = v::money(
                l["balance"].as_str(),
                l["currency"].as_str().unwrap_or("USD"),
            );
            let (open_id, open_name, unlink_id) = (id.clone(), name.clone(), id.clone());
            let link_id = format!("asset-loan-{i}");
            let mut row = div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_3()
                .child(tag(
                    link_id.clone(),
                    controls::link(link_id, name.clone()).on_press(move |w, cx| {
                        crate::shell::navigate(
                            Route::Account {
                                id: open_id.clone(),
                                name: open_name.clone(),
                            },
                            w,
                            cx,
                        )
                    }),
                ))
                .child(div().text_color(hsla(t.text_secondary)).child(balance));
            if !closed {
                let uid = format!("asset-unlink-{i}");
                row = row.child(tag(
                    uid.clone(),
                    controls::button(uid, "Unlink", ButtonKind::Quiet)
                        .accessibility_label(format!("Unlink {name}"))
                        .on_press(ui::pressed(cx, move |this: &mut Self, _, cx| {
                            this.secure(unlink_id.clone(), None, cx)
                        })),
                ));
            }
            section = section.child(row);
        }
        if !closed
            && free
            && let Some(choice) = &self.link
        {
            let chosen = !self.link_choice.is_empty();
            section = section.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        tag(
                            "asset-link-choice",
                            choice.element("asset-link-choice", "Loan to link", false),
                        )
                        .w(rems(16.)),
                    )
                    .child(tag(
                        "asset-link",
                        controls::button("asset-link", "Link", ButtonKind::Standard)
                            .disabled(!chosen)
                            .on_press(ui::pressed(cx, |this: &mut Self, _, cx| {
                                let loan = this.link_choice.clone();
                                let asset = this.id.clone();
                                if !loan.is_empty() {
                                    this.secure(loan, Some(asset), cx)
                                }
                            })),
                    )),
            );
        }
        Some(section.into_any_element())
    }

    /// The Equity card (the web's `EquityCard`), when the asset secures a loan.
    fn equity_card(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let e = &self.equity;
        if e.is_null() || e["has_linked_loans"] != true {
            return None;
        }
        let t = tokens(cx);
        let currency = e["currency"].as_str().unwrap_or("USD");
        let mut head = div()
            .flex()
            .flex_wrap()
            .justify_between()
            .items_start()
            .gap_4()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(heading("equity-title", "Equity"))
                    .child(
                        div()
                            .text_sm()
                            .text_color(hsla(t.text_secondary))
                            .child(equity_sentence(e, &self.accounts)),
                    ),
            );
        if let Some(equity) = e["equity"].as_str() {
            let mut right = div()
                .id("equity-figure")
                .role(Role::Group)
                .aria_label(format!("Equity {}", v::money(Some(equity), currency)))
                .flex()
                .flex_col()
                .items_end()
                .child(
                    div()
                        .text_2xl()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .child(v::money(Some(equity), currency)),
                );
            if let Some(owned) = e["owned_percent"].as_str() {
                right = right.child(div().text_sm().text_color(hsla(t.text_secondary)).child(
                    format!(
                        "You own {owned}% · loan to value {}%",
                        e["loan_to_value_percent"].as_str().unwrap_or("—")
                    ),
                ));
            }
            head = head.child(right);
        }
        let mut c = card("equity-card", "Equity", cx).child(head);
        if e["series"].as_array().is_some_and(Vec::is_empty) {
            c = c.child(
                div()
                    .text_sm()
                    .text_color(hsla(t.text_secondary))
                    .child("The property and its linked loans use different currencies."),
            );
            return Some(c.into_any_element());
        }
        let parts = built_from(e);
        let wide = window.viewport_size().width > gpui::px(1180.);
        let mut chart = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap_1()
            .child(self.equity_plot.clone());
        if let Some(n) = future_note(e) {
            chart = chart.child(div().text_sm().text_color(hsla(t.text_secondary)).child(n));
        }
        let mut side = div().flex_1().min_w_0().flex().flex_col().gap_3();
        if !parts.is_empty() {
            let last = parts.len() - 1;
            let rows = parts
                .into_iter()
                .enumerate()
                .map(|(i, (label, amount))| {
                    let r = if i == last {
                        Row::total(format!("built-{i}"), format!("{label}: {amount}"))
                    } else {
                        Row::item(format!("built-{i}"), format!("{label}: {amount}"))
                    };
                    r.cell(label).cell(amount)
                })
                .collect();
            side = side.child(
                Table::new(
                    "equity-built",
                    "Built from",
                    vec![
                        Column::fill("part", "Built from"),
                        Column::amount("amount", "Amount"),
                    ],
                )
                .rows(rows)
                .render(window, cx),
            );
        }
        if let Some(p) = e["principal_paid_this_year"].as_str() {
            side = side.child(
                div()
                    .text_sm()
                    .text_color(hsla(t.text_secondary))
                    .child(format!(
                        "In {} you paid down {} of principal.",
                        e["as_of"].as_str().unwrap_or("").get(..4).unwrap_or(""),
                        v::money(Some(p), currency)
                    )),
            );
        }
        c = c.child(
            div()
                .flex()
                .when(wide, |d| d.flex_row())
                .when(!wide, |d| d.flex_col())
                .gap_6()
                .child(chart)
                .child(side),
        );
        let _ = facts;
        Some(c.into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn home() -> Value {
        json!({
            "id": "home", "type": "property", "currency": "USD", "equity": "177795.65",
            "secured_loan_ids": ["mortgage"],
            "asset": {"kind": "house", "acquired_on": "2021-07-01", "last_valued": "2026-08-26",
                "revalue_after_days": 90, "stale": true, "money_put_in": "425000.0000", "gain": "37500.0000"}
        })
    }

    #[test]
    fn the_assets_facts_read_as_the_web() {
        let d = home();
        assert_eq!(
            asset_facts(&d),
            [
                "House · acquired Jul 1, 2021",
                "Value last stated Aug 26, 2026 · reminder after 90 days",
                "Money put in $425,000.00 · Gain +$37,500.00"
            ]
        );
        assert_eq!(
            stale_warning(&d).unwrap(),
            "This value is older than 90 days. Record a new one."
        );
        assert_eq!(
            equity_line(&d).unwrap(),
            (
                "$177,795.65".into(),
                "(value less the loan it secures)".into()
            )
        );
    }

    #[test]
    fn the_equity_card_names_the_loans_and_what_built_it() {
        let e = json!({
            "currency": "USD", "as_of": "2026-12-24", "value": "462500.00", "owed": "284704.35",
            "equity": "177795.65", "follows_schedule": true, "holds_owed": false,
            "loans": [{"account_id": "mortgage", "owed": "284704.35", "currency": "USD"}],
            "breakdown": {"down_payment": "85000", "principal_paid_down": "55295.65", "change_in_value": "37500", "improvements": "0"},
            "series": [
                {"date": "2026-12-24", "value": "462500.00", "owed": "284704.35"},
                {"date": "2027-12-01", "value": "462500.00", "owed": "270000.00"}
            ]
        });
        let accounts = json!([{"id": "mortgage", "name": "Mortgage"}]);
        assert_eq!(
            equity_sentence(&e, &accounts),
            "Value $462,500.00 less Mortgage $284,704.35"
        );
        let b = built_from(&e);
        assert_eq!(b[2], ("Change in value", "+$37,500.00".into()));
        assert_eq!(b[4], ("Equity today", "$177,795.65".into()));
        assert_eq!(
            future_note(&e).unwrap(),
            "Lighter after today: your schedule, value held at $462,500"
        );
    }
}
