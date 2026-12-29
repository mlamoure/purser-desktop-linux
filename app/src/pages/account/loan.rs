//! A loan's cards on its account page (DESIGN.md §5, P2; issue #81, L91), from the web's
//! `components/loans/LoanSummary.tsx`, `LoanPayoffCard.tsx` and `AssetPanel.tsx`:
//!
//! - **Loan**: the terms line (rate, payment, next due, start and term, Secured by as a link),
//!   Record balance (the page's main action), Change balance… and Edit terms…, then the four
//!   figures. Without terms: what the balance is, and Add loan terms….
//! - **Payoff**: the chart from the chart kit (`charts::payoff`) with the what-if beside it,
//!   updating as you type, then the comparison table.
//!
//! Every figure is the payoff read's; the words are the web's.

use super::cards::Cards;
use super::options::{PAYMENT_PERIODS, Task, percent};
use crate::appearance::{hsla, tokens};
use crate::charts::read::Money;
use crate::kit::controls::{self, Kind as ButtonKind};
use crate::kit::field::{Field, tag};
use crate::kit::table::{Align, Column, Row, Table, Width};
use crate::kit::values as v;
use crate::nav::Route;
use crate::ui::{self, PressExt as _};
use gpui::{AnyElement, App, Context, Div, IntoElement, Role, Window, div, prelude::*, px, rems};
use gpui_component::Disableable as _;
use gpui_component::checkbox::Checkbox;
use gpui_component::input::Input;
use serde_json::Value;

/// A month as the loan's figures name it: "Aug 2045" (the web's `payoffMonth`).
pub fn payoff_month(day: Option<&str>) -> String {
    match day.and_then(v::ymd) {
        Some((y, m, _)) if (1..=12).contains(&m) => {
            format!("{} {y}", &v::MONTHS[m as usize - 1][..3])
        }
        _ => v::MISSING.into(),
    }
}

fn money(value: &Value, currency: &str) -> String {
    v::money(value.as_str(), currency)
}

/// A number of months as years and months: "1 year 2 months", or "1 yr 2 mo" in the table.
pub fn duration(count: i64, compact: bool) -> String {
    let n = count.abs();
    let (y, m) = (n / 12, n % 12);
    let mut parts = vec![];
    if y > 0 {
        parts.push(if compact {
            format!("{y} yr")
        } else {
            v::plural(y, "year", "years")
        });
    }
    if m > 0 {
        parts.push(if compact {
            format!("{m} mo")
        } else {
            v::plural(m, "month", "months")
        });
    }
    parts.join(" ")
}

fn payoff_difference(months: Option<i64>, compact: bool) -> String {
    match months {
        None => String::new(),
        Some(0) => "same payoff month".into(),
        Some(n) => format!(
            "{} {}",
            duration(n, compact),
            if n > 0 { "sooner" } else { "later" }
        ),
    }
}

fn interest_difference(interest: Option<&str>, currency: &str) -> String {
    let Some(i) = interest else {
        return String::new();
    };
    match crate::money::Amount::parse(i) {
        Some(a) if v::sign(i) != 0 => format!(
            "{} {}",
            a.abs().display_in(currency),
            if v::sign(i) > 0 { "less" } else { "more" }
        ),
        Some(_) => "same interest".into(),
        None => String::new(),
    }
}

/// The what-if's query (the web's `whatIfQuery`): the extra payment, the one-time payment with
/// its day (and recast), the adjustable rate; nothing when every field is empty.
pub fn what_if_query(
    extra: &str,
    once: &str,
    on: &str,
    recast: bool,
    rate: &str,
) -> Option<Vec<(&'static str, String)>> {
    let once_set = !once.is_empty() && !on.is_empty();
    if extra.is_empty() && !once_set && rate.is_empty() {
        return None;
    }
    let mut q = vec![];
    if !extra.is_empty() {
        q.push(("extra", extra.to_string()));
    }
    if once_set {
        q.push(("once_amount", once.to_string()));
        q.push(("once_on", on.to_string()));
        q.push(("recast", recast.to_string()));
    }
    if !rate.is_empty() {
        q.push(("rate", rate.to_string()));
    }
    Some(q)
}

/// The terms line's facts, in the web's words (`LoanTermsLine`).
pub fn terms_line(p: &Value) -> Vec<String> {
    let currency = p["currency"].as_str().unwrap_or("USD");
    let scheduled = p["has_payment_schedule"] == true;
    let mut facts = vec![format!(
        "{} {}",
        percent(p["current_annual_rate"].as_str().unwrap_or("0")),
        p["rate_type"].as_str().unwrap_or("fixed")
    )];
    let payment = if scheduled {
        &p["scheduled_payment"]
    } else {
        &p["required_payment"]
    };
    if payment.is_string() {
        let cadence = if scheduled {
            p["scheduled_cadence"]
                .as_str()
                .unwrap_or_default()
                .to_lowercase()
        } else {
            v::choice(PAYMENT_PERIODS, p["payment_frequency"].as_str()).to_lowercase()
        };
        let mut s = format!(
            "{} {}",
            money(payment, currency),
            if scheduled { "scheduled" } else { "required" }
        );
        if !cadence.is_empty() {
            s.push(' ');
            s.push_str(&cadence);
        }
        facts.push(s);
    }
    if let Some(due) = p["next_due_on"].as_str() {
        let mut s = format!("Next due {}", v::date(due));
        if p["next_due_amount"].is_string() {
            s.push_str(&format!(
                ": {} required",
                money(&p["next_due_amount"], currency)
            ));
        }
        facts.push(s);
    }
    let months = p["term_months"].as_i64().unwrap_or(0);
    facts.push(format!(
        "Started {} · {}",
        payoff_month(p["started_on"].as_str()),
        duration(months, false)
    ));
    if p["rate_type"] == "adjustable"
        && let Some(on) = p["next_rate_change_on"].as_str()
    {
        facts.push(format!("Next change {}", v::date(on)));
    }
    if let Some(on) = p["interest_only_until"].as_str() {
        facts.push(format!("Interest only until {}", v::date(on)));
    }
    facts
}

/// The four figures (`LoanFigures`): label, value, and the line under it.
pub fn figures(p: &Value) -> Vec<(String, String, Vec<String>)> {
    let currency = p["currency"].as_str().unwrap_or("USD");
    let basis = if p["has_payment_schedule"] == true {
        "On your schedule"
    } else {
        "On required payments"
    };
    let saved = p["lifetime_interest_saved"]
        .as_str()
        .and_then(Money::parse)
        .map(|m| {
            format!(
                " · about {} less over the life of the loan",
                crate::charts::words::whole(&m, currency)
            )
        })
        .unwrap_or_default();
    let original = p["original_payoff_on"]
        .as_str()
        .map(|d| format!(" · original date {}", payoff_month(Some(d))))
        .unwrap_or_default();
    let mut payoff_lines = vec![format!("{basis}{original}")];
    if p["rate_type"] == "adjustable" {
        payoff_lines.push(format!(
            "If the rate rises to its caps · {}",
            payoff_month(p["caps_payoff_on"].as_str())
        ));
    }
    vec![
        (
            "Interest paid to date".into(),
            money(&p["interest_paid_to_date"], currency),
            vec![],
        ),
        (
            format!("Interest paid in {} so far", p["year"]),
            money(&p["interest_paid_ytd"], currency),
            vec![],
        ),
        (
            "Interest still to pay".into(),
            money(&p["interest_still_to_pay"], currency),
            vec![format!("{basis}{saved}")],
        ),
        (
            "Projected payoff".into(),
            payoff_month(p["projected_payoff_on"].as_str()),
            payoff_lines,
        ),
    ]
}

/// The what-if's result in a sentence (the web's `scenarioSummary`).
pub fn scenario_summary(p: &Value) -> Option<String> {
    let w = p["what_if"].as_object()?;
    let currency = p["currency"].as_str().unwrap_or("USD");
    let months = w.get("months_sooner").and_then(Value::as_i64);
    let interest = w.get("interest_less").and_then(Value::as_str);
    let interest_text = interest_difference(interest, currency);
    let same_interest = interest.is_some_and(|i| v::sign(i) == 0);
    let Some(months) = months else {
        if same_interest {
            return Some("The what-if has the same interest as your schedule.".into());
        }
        if !interest_text.is_empty() {
            return Some(format!(
                "The what-if has {interest_text} interest than your schedule."
            ));
        }
        let result = |day: Option<&str>| match day {
            Some(d) => format!("projects payoff in {}", payoff_month(Some(d))),
            None => "has no projected payoff".into(),
        };
        return Some(format!(
            "The what-if {}. Your schedule {}.",
            result(p["curves"]["what_if"]["projected_payoff_on"].as_str()),
            result(p["projected_payoff_on"].as_str())
        ));
    };
    let payoff = if months == 0 {
        "The what-if has the same payoff month as your schedule".to_string()
    } else {
        format!(
            "The what-if is {} than your schedule",
            payoff_difference(Some(months), false)
        )
    };
    Some(if interest_text.is_empty() {
        format!("{payoff}.")
    } else if same_interest {
        format!("{payoff} and the same interest.")
    } else {
        format!("{payoff} and {interest_text} interest.")
    })
}

/// The comparison table's rows (`PayoffComparison`): required, your schedule where the loan
/// has one, then the what-if. Each: the line's name, a warning, paid, payoff (and balloon),
/// interest still to pay, against required.
pub fn comparison(p: &Value) -> Vec<[String; 6]> {
    let currency = p["currency"].as_str().unwrap_or("USD");
    let scheduled = p["has_payment_schedule"] == true;
    let mut rows: Vec<&Value> = p["comparison"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|r| r["kind"] != "what_if" && (r["kind"] != "scheduled" || scheduled))
        .collect();
    rows.extend(
        p["comparison"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|r| r["kind"] == "what_if"),
    );
    rows.into_iter()
        .map(|r| {
            let kind = r["kind"].as_str().unwrap_or_default();
            let label = match kind {
                "required" => "Required payments",
                "scheduled" => "Your schedule",
                _ => "What-if",
            };
            let warning = if r["balance_grows"] == true {
                "This payment does not cover the interest; the balance grows.".to_string()
            } else {
                String::new()
            };
            let mut paid = vec![];
            if r["paid_per_period"].is_string() {
                paid.push(money(&r["paid_per_period"], currency));
            }
            if kind == "what_if"
                && let Some(once) = p["what_if"]["once_amount"].as_str()
            {
                paid.push(format!("{} once", v::money(Some(once), currency)));
            }
            let paid = if paid.is_empty() {
                v::MISSING.to_string()
            } else {
                paid.join(" + ")
            };
            let mut payoff = payoff_month(r["projected_payoff_on"].as_str());
            if let Some(b) = p["curves"][kind]["balloon"].as_object() {
                payoff.push_str(&format!(
                    " · balloon of {} due {}",
                    v::money(b.get("amount").and_then(Value::as_str), currency),
                    v::date_opt(b.get("date").and_then(Value::as_str))
                ));
            }
            let against = [
                payoff_difference(r["months_sooner"].as_i64(), true),
                interest_difference(r["interest_less"].as_str(), currency),
            ]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" · ");
            [
                label.to_string(),
                warning,
                paid,
                payoff,
                money(&r["interest_still_to_pay"], currency),
                if against.is_empty() {
                    v::MISSING.into()
                } else {
                    against
                },
            ]
        })
        .collect()
}

/// "Paid per month" where every payment is monthly, else "Paid per period".
fn per_month(p: &Value) -> bool {
    p["payment_frequency"] == "monthly"
        && (p["has_payment_schedule"] != true
            || p["scheduled_cadence"]
                .as_str()
                .is_some_and(|c| c.eq_ignore_ascii_case("monthly")))
}

/// A card: a bordered box on the raised colour, as every card in the app.
pub(super) fn card(id: &'static str, label: &str, cx: &App) -> gpui::Stateful<Div> {
    let t = tokens(cx);
    div()
        .id(id)
        .role(Role::Region)
        .aria_label(label.to_string())
        .flex()
        .flex_col()
        .gap_3()
        .p_4()
        .rounded_lg()
        .border_1()
        .border_color(hsla(t.border))
        .bg(hsla(t.raised))
}

/// A card's heading.
pub(super) fn heading(id: &str, words: &str) -> impl IntoElement {
    ui::heading(id.to_string(), 2, words.to_string())
        .text_base()
        .font_weight(gpui::FontWeight::SEMIBOLD)
}

/// A line of facts that wraps (a single thing's facts, §17.4).
pub(super) fn facts(id: &'static str, items: Vec<AnyElement>) -> gpui::Stateful<Div> {
    div()
        .id(id)
        .role(Role::List)
        .flex()
        .flex_wrap()
        .items_center()
        .gap_x_5()
        .gap_y_1()
        .text_sm()
        .children(items)
}

/// A figure tile: its label, its value large, the lines under it.
pub(super) fn tile(
    i: usize,
    label: String,
    value: String,
    lines: Vec<String>,
    cx: &App,
) -> impl IntoElement {
    let t = tokens(cx);
    div()
        .id(gpui::SharedString::from(format!("loan-figure-{i}")))
        .role(Role::Group)
        .aria_label(format!("{label}: {value}"))
        .flex_1()
        .min_w(rems(11.))
        .flex()
        .flex_col()
        .gap_1()
        .p_3()
        .rounded_md()
        .bg(hsla(t.surface))
        .child(
            div()
                .text_xs()
                .text_color(hsla(t.text_secondary))
                .child(label),
        )
        .child(
            div()
                .text_xl()
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .child(value),
        )
        .children(
            lines
                .into_iter()
                .map(|l| div().text_xs().text_color(hsla(t.text_secondary)).child(l)),
        )
}

impl Cards {
    pub(super) fn loan_cards(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let closed = !self.detail["closed_at"].is_null();
        let has_terms = self.terms.as_ref().is_some_and(|t| !t.is_null());
        let t = tokens(cx);
        let mut out = vec![];
        let mut loan = card(
            "loan-card",
            if has_terms { "Loan" } else { "Loan balance" },
            cx,
        );
        let p = self.shown_payoff().clone();
        if has_terms {
            loan = loan.child(heading("loan-title", "Loan"));
            if !p.is_null() {
                let mut items: Vec<AnyElement> = terms_line(&p)
                    .into_iter()
                    .enumerate()
                    .map(|(i, f)| {
                        div()
                            .id(("loan-fact", i))
                            .role(Role::ListItem)
                            .child(f)
                            .into_any_element()
                    })
                    .collect();
                if let Some(id) = p["secured_by"]["id"].as_str() {
                    let (id, name) = (
                        id.to_string(),
                        p["secured_by"]["name"].as_str().unwrap_or("").to_string(),
                    );
                    items.push(
                        div()
                            .id("loan-fact-secured")
                            .role(Role::ListItem)
                            .flex()
                            .items_center()
                            .gap_1()
                            .child("Secured by")
                            .child(tag(
                                "loan-secured-by",
                                controls::link("loan-secured-by", name.clone()).on_press(
                                    move |w, cx| {
                                        crate::shell::navigate(
                                            Route::Account {
                                                id: id.clone(),
                                                name: name.clone(),
                                            },
                                            w,
                                            cx,
                                        )
                                    },
                                ),
                            ))
                            .into_any_element(),
                    );
                }
                loan = loan.child(facts("loan-terms-line", items));
            }
        } else if self.terms.is_some() {
            let mut words = "The balance is the register. Record the balance your lender states, or a change the register does not show (interest, a fee).".to_string();
            if crate::register::wire::has_feed(&self.detail) {
                words.push_str(" This loan follows its lender: an entry you make is kept, and the next sync on or after its date brings the balance back to the lender's figure.");
            }
            loan = loan.child(
                div()
                    .text_sm()
                    .text_color(hsla(t.text_secondary))
                    .child(words),
            );
        }
        if !closed {
            loan = loan.child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(tag(
                        "loan-record",
                        controls::command(
                            "loan-record",
                            "Record balance…",
                            crate::commands::CommandId::RecordBalance,
                            ButtonKind::Main,
                        )
                        .on_press(ui::pressed(cx, |this: &mut Self, w, cx| {
                            this.start(Task::Record, w, cx)
                        })),
                    ))
                    .child(tag(
                        "loan-change",
                        controls::button("loan-change", "Change balance…", ButtonKind::Standard)
                            .on_press(ui::pressed(cx, |this: &mut Self, w, cx| {
                                this.start(Task::Change, w, cx)
                            })),
                    ))
                    .when(self.terms.is_some(), |d| {
                        d.child(tag(
                            "loan-terms",
                            controls::button(
                                "loan-terms",
                                if has_terms {
                                    "Edit terms…"
                                } else {
                                    "Add loan terms…"
                                },
                                ButtonKind::Standard,
                            )
                            .on_press(ui::pressed(cx, |this: &mut Self, w, cx| {
                                this.start(Task::Terms, w, cx)
                            })),
                        ))
                    }),
            );
        }
        loan = loan.children(self.said_line(cx));
        if has_terms && !p.is_null() {
            loan = loan.child(
                div().flex().flex_wrap().gap_3().children(
                    figures(&p)
                        .into_iter()
                        .enumerate()
                        .map(|(i, (l, v, s))| tile(i, l, v, s, cx)),
                ),
            );
        }
        out.push(loan.into_any_element());
        if has_terms && !p.is_null() {
            out.push(self.payoff_card(&p, window, cx).into_any_element());
        }
        out
    }

    fn payoff_card(
        &mut self,
        p: &Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let t = tokens(cx);
        let currency = p["currency"].as_str().unwrap_or("USD").to_string();
        let mut intro = format!(
            "From the balance on {} ({}). Past months open in the register.",
            v::date_opt(p["as_of"].as_str()),
            money(&p["balance_owed"], &currency)
        );
        if p["assumes_no_draws"] == true {
            intro.push_str(" Projected payoff assumes no new draws.");
        }
        // The what-if beside the chart where the window has room, under it where it has not.
        let wide = window.viewport_size().width > px(1180.);
        let body = div()
            .flex()
            .when(wide, |d| d.flex_row().items_start())
            .when(!wide, |d| d.flex_col())
            .gap_4()
            .child(div().flex_1().min_w_0().child(self.plot.clone()))
            .child(self.what_if_panel(p, wide, cx));
        card("payoff-card", "Payoff", cx)
            .child(heading("payoff-title", "Payoff"))
            .child(
                div()
                    .text_sm()
                    .text_color(hsla(t.text_secondary))
                    .child(intro),
            )
            .child(body)
            .child(self.comparison_table(p, window, cx))
    }

    fn what_if_panel(&mut self, p: &Value, wide: bool, cx: &mut Context<Self>) -> AnyElement {
        let t = tokens(cx);
        let Some(w) = &self.what_if else {
            return div().into_any_element();
        };
        let adjustable = p["rate_type"] == "adjustable";
        let can_recast = !w.once_amount.read(cx).value().trim().is_empty()
            && w.once_on.read(cx).value().is_some();
        let has_inputs = self.what_if_query(cx).is_some() || w.recast;
        let input = |id: &'static str,
                     label: &'static str,
                     i: &gpui::Entity<gpui_component::input::InputState>| {
            Field::new(id, label).child(tag(
                format!("{id}-input"),
                Input::new(i).aria_label(label.to_string()),
            ))
        };
        let mut panel = div()
            .id("what-if")
            .role(Role::Group)
            .aria_label("What-if, on top of your schedule")
            .when(wide, |d| d.w(rems(21.)).flex_shrink_0())
            .flex()
            .flex_col()
            .gap_3()
            .p_3()
            .rounded_md()
            .bg(hsla(t.surface))
            .child(heading("what-if-title", "What-if, on top of your schedule"))
            .child(input("what-if-extra", "Extra each payment", &w.extra))
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(div().flex_1().child(input(
                        "what-if-once",
                        "One-time payment",
                        &w.once_amount,
                    )))
                    .child(
                        div()
                            .flex_1()
                            .child(Field::new("what-if-on", "On").child(w.once_on.clone())),
                    ),
            );
        if adjustable {
            panel = panel.child(input("what-if-rate", "Rate from next change (%)", &w.rate));
        }
        let recast = w.recast && can_recast;
        panel = panel.child(tag(
            "what-if-recast",
            Checkbox::new("what-if-recast")
                .label("Recast after it (lower the required payment, keep the end date)")
                .checked(recast)
                .disabled(!can_recast)
                .on_press(ui::pressed(cx, |this: &mut Self, _, cx| {
                    if let Some(w) = &mut this.what_if {
                        w.recast = !w.recast;
                    }
                    this.what_if_changed(cx);
                })),
        ));
        let summary = self.scenario.as_ref().and_then(scenario_summary);
        panel = panel
            .child(
                div()
                    .id("what-if-result")
                    .role(Role::Status)
                    .text_sm()
                    .text_color(hsla(t.accent))
                    .children(summary)
                    .when(self.updating, |d| d.child("Updating what-if…"))
                    .children(
                        self.what_if_error
                            .clone()
                            .map(|e| div().text_color(hsla(t.negative)).child(e)),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(tag(
                        "what-if-clear",
                        controls::button("what-if-clear", "Clear", ButtonKind::Standard)
                            .disabled(!has_inputs)
                            .on_press(ui::pressed(cx, |this: &mut Self, w, cx| {
                                this.clear_what_if(w, cx)
                            })),
                    ))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .text_xs()
                            .text_color(hsla(t.text_secondary))
                            .child("Change your payments under")
                            .child(tag(
                                "what-if-bills",
                                controls::link("what-if-bills", "Bills & income").on_press(
                                    |w, cx| crate::shell::navigate(Route::BillsAndIncome, w, cx),
                                ),
                            )),
                    ),
            );
        panel.into_any_element()
    }

    fn comparison_table(
        &self,
        p: &Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = tokens(cx);
        // A narrow page has no room for five columns: the last two go under the row's name.
        let stacked = self.compact;
        let rows = comparison(p)
            .into_iter()
            .enumerate()
            .map(|(i, [label, warning, paid, payoff, interest, against])| {
                let what_if = label == "What-if";
                let name = div()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .child(label.clone()),
                    )
                    .when(!warning.is_empty(), |d| {
                        d.child(
                            div()
                                .text_xs()
                                .text_color(hsla(t.warning))
                                .child(warning.clone()),
                        )
                    })
                    .when(stacked, |d| {
                        let mut words = format!("Interest still to pay {interest}");
                        if against != "—" {
                            words = format!("{words} · {against}");
                        }
                        d.min_w_0().child(
                            div()
                                .debug_selector(move || format!("payoff-under-{i}"))
                                .whitespace_normal()
                                .line_clamp(4)
                                .text_xs()
                                .text_color(hsla(t.text_secondary))
                                .child(words),
                        )
                    });
                let row = Row::item(
                    format!("payoff-row-{i}"),
                    format!(
                        "{label}: paid {paid}, payoff {payoff}, interest {interest}, {against}"
                    ),
                )
                .cell(name)
                .cell(paid)
                .cell(payoff)
                .tint(what_if.then(|| hsla(t.accent).opacity(0.08)));
                if stacked {
                    return row;
                }
                // The room left of the figures: the words take a second line where it is short.
                row.cell(interest).cell(
                    div()
                        .min_w_0()
                        .whitespace_normal()
                        .line_clamp(4)
                        .text_right()
                        .child(against),
                )
            })
            .collect();
        let paid = if per_month(p) {
            "Paid per month"
        } else {
            "Paid per period"
        };
        let fit = |words: &str, size: f32, floor: f32| {
            crate::kit::table::text_width(words, rems(size), rems(floor), window, cx)
        };
        let mut columns = vec![
            // Which payments a row is about is never cut (a monospace UI font needs the more);
            // the comparison in words gives way.
            if stacked {
                Column::fill("line", "From today")
            } else {
                Column::whole("line", "From today", fit("Required payments", 1., 8.5))
            },
            Column::number("paid", paid, fit(paid, 0.875, 7.)),
            Column::number(
                "payoff",
                "Projected payoff",
                fit("Projected payoff", 0.875, 7.5),
            ),
        ];
        if !stacked {
            columns.extend([
                Column::number(
                    "interest",
                    "Interest still to pay",
                    fit("Interest still to pay", 0.875, 8.5),
                ),
                Column::new("against", "Against required", Width::Fill, Align::End),
            ]);
        }
        let table = Table::new("payoff-comparison", "Payoff comparison", columns)
            .end_width(rems(0.))
            .rows(rows)
            .render(window, cx);
        tag("payoff-comparison", table).w_full().into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn payoff() -> Value {
        json!({
            "currency": "USD", "as_of": "2026-12-24", "balance_owed": "284704.3500",
            "current_annual_rate": "3.2500", "rate_type": "fixed",
            "has_payment_schedule": true, "scheduled_payment": "1700.0000", "scheduled_cadence": "Monthly",
            "required_payment": "1479.70", "payment_frequency": "monthly",
            "next_due_on": "2027-01-01", "next_due_amount": "1479.70",
            "started_on": "2021-07-01", "term_months": 360,
            "interest_paid_to_date": "56065.71", "interest_paid_ytd": "9446.6700", "year": 2026,
            "interest_still_to_pay": "95158.42", "lifetime_interest_saved": "41012.33",
            "projected_payoff_on": "2045-08-01", "original_payoff_on": "2051-08-01",
            "comparison": [
                {"kind": "required", "paid_per_period": "1479.70", "projected_payoff_on": "2051-08-01", "interest_still_to_pay": "136170.75", "balance_grows": false},
                {"kind": "scheduled", "paid_per_period": "1700.00", "projected_payoff_on": "2045-08-01", "interest_still_to_pay": "95158.42", "months_sooner": 72, "interest_less": "41012.33", "balance_grows": false}
            ],
            "curves": {}
        })
    }

    #[test]
    fn the_terms_line_and_figures_read_as_the_web() {
        let p = payoff();
        assert_eq!(
            terms_line(&p),
            [
                "3.25% fixed",
                "$1,700.00 scheduled monthly",
                "Next due Jan 1, 2027: $1,479.70 required",
                "Started Jul 2021 · 30 years"
            ]
        );
        let f = figures(&p);
        assert_eq!(f[0].1, "$56,065.71");
        assert_eq!(f[1].0, "Interest paid in 2026 so far");
        assert_eq!(f[1].1, "$9,446.67");
        assert_eq!(
            f[2].2[0],
            "On your schedule · about $41,012 less over the life of the loan"
        );
        assert_eq!(f[3].1, "Aug 2045");
        assert_eq!(f[3].2[0], "On your schedule · original date Aug 2051");
    }

    #[test]
    fn the_comparison_and_what_if_say_it_in_words() {
        let mut p = payoff();
        let rows = comparison(&p);
        assert_eq!(rows[0][0], "Required payments");
        assert_eq!(rows[0][5], "—");
        assert_eq!(rows[1][3], "Aug 2045");
        assert_eq!(rows[1][5], "6 yr sooner · $41,012.33 less");
        assert!(per_month(&p));
        assert_eq!(scenario_summary(&p), None);
        p["what_if"] =
            json!({"months_sooner": 14, "interest_less": "8200.00", "once_amount": "5000"});
        assert_eq!(
            scenario_summary(&p).unwrap(),
            "The what-if is 1 year 2 months sooner than your schedule and $8,200.00 less interest."
        );
        p["what_if"] = json!({"months_sooner": null, "interest_less": "0"});
        assert_eq!(
            scenario_summary(&p).unwrap(),
            "The what-if has the same interest as your schedule."
        );
    }

    #[test]
    fn the_what_if_asks_only_for_what_is_filled() {
        assert_eq!(what_if_query("", "", "", false, ""), None);
        assert_eq!(
            what_if_query("200.00", "5000", "", true, ""),
            Some(vec![("extra", "200.00".into())])
        );
        assert_eq!(
            what_if_query("", "5000", "2027-03-01", true, "").unwrap()[2],
            ("recast", "true".into())
        );
        assert_eq!(payoff_month(Some("2045-08-01")), "Aug 2045");
        assert_eq!(payoff_month(None), "—");
        assert_eq!(duration(13, true), "1 yr 1 mo");
    }
}
