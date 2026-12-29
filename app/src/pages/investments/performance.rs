//! Performance (design P6; the web's `pages/investments/Performance.tsx`, decisions 344, 346,
//! 374): the period (one segmented control, or Custom with its two date fields), the benchmarks
//! as chips to add and remove (your target mix among them), three figures, why a benchmark has
//! no figures in a sentence, the chart, where the change came from with its total, and who did
//! the work as a table. Every figure is `GET /investments/performance`'s; the bars of "where the
//! change came from" are the only numbers worked out here, and only for their pixel positions.
use super::render::{rows, text};
use super::tax::{
    ListFocus, Probes, card_heading, gain, list_keys, money_cell, probe, tile, tone, toolbar,
};
use super::*;
use crate::{
    appearance::{hsla, tokens},
    charts::{draw::Palette, investments::class_label},
    commands::OpenItem,
    kit::{
        controls::{self, Kind},
        date_field::{DateField, DateFieldEvent},
        menu::{At, Item, Menu},
        table::{Column, Row, Table},
        values as v,
    },
    pages::bills::widgets::note,
    shell,
    ui::{self, PressExt as _},
};
use gpui::{AnyElement, Div, div, px, relative, rems};
use rust_decimal::{Decimal, prelude::ToPrimitive};
use std::rc::Rc;

/// The benchmark that names "Your target mix" (decision 374).
pub(super) const TARGET_MIX: &str = "mix:target";
pub(super) const TARGET_MIX_NAME: &str = "Your target mix";

/// The period choices (the web's `PERIOD_OPTIONS`).
pub(super) const PERIODS: [(&str, &str); 8] = [
    ("1m", "1M"),
    ("3m", "3M"),
    ("6m", "6M"),
    ("ytd", "YTD"),
    ("1y", "1Y"),
    ("3y", "3Y"),
    ("5y", "5Y"),
    ("all", "All"),
];

/// The breakdowns (the web's `BREAKDOWNS`).
const BREAKDOWNS: [(&str, &str); 4] = [
    ("account", "By account"),
    ("holding", "By holding"),
    ("tax_treatment", "By tax type"),
    ("asset_class", "By asset class"),
];

/// "S&P 500 (SPY)", the symbol alone without a preset name, or "Your target mix" (the web's
/// `benchmarkLabel`).
pub(super) fn benchmark_label(symbol: &str) -> String {
    if symbol == TARGET_MIX {
        return TARGET_MIX_NAME.into();
    }
    let name = match symbol {
        "SPY" => "S&P 500",
        "VTI" => "Total US market",
        "VT" => "Total world",
        "BND" => "US bonds",
        "QQQ" => "Nasdaq-100",
        _ => return symbol.into(),
    };
    format!("{name} ({symbol})")
}

/// "8.10" → "8.1": a decimal the server sent, without trailing zeros (the web's `trimDecimal`).
fn trim(value: &str) -> String {
    if value.contains('.') {
        value
            .trim_end_matches('0')
            .trim_end_matches('.')
            .to_string()
    } else {
        value.to_string()
    }
}

/// A rate the server sent: "23.78%", "2.47% a year", or "—" (the web's `rateText`, two decimals
/// as §17.4 asks of a return).
pub(super) fn rate_text(rate: &Value) -> String {
    match rate["value"].as_str() {
        Some(value) => format!(
            "{}{}",
            v::return_percent(value),
            if rate["basis"] == "yearly" {
                " a year"
            } else {
                ""
            }
        ),
        None => v::MISSING.into(),
    }
}

/// Why a figure is unknown, in a few words (the web's `REASONS`).
pub(super) fn reason_text(reason: Option<&str>) -> &'static str {
    match reason.unwrap_or_default() {
        "nothing_invested" => "nothing was invested",
        "no_rate" => "no rate fits these amounts",
        "value_wiped_out" => "the value fell to zero",
        "no_value" => "no value in this period",
        "no_provider" => "no market-data provider",
        "pending" => "still fetching its prices",
        "no_closes" => "no prices that early",
        "no_total_return" => "no dividend data for a day",
        "no_basis" => "no cost basis",
        "no_target" => "no target mix for this scope",
        "no_class_benchmark" => "a class in the target has no ETF",
        "scope_only" => "the target mix compares the whole scope",
        _ => "not known",
    }
}

/// "+1.3 pts" (the web's `pointsText`).
pub(super) fn points_text(points: Option<&str>) -> String {
    match points {
        None => v::MISSING.into(),
        Some(p) => format!("{}{} pts", if v::sign(p) > 0 { "+" } else { "" }, trim(p)),
    }
}

/// "you did 1.28 points better" (the web's `differenceText`).
pub(super) fn difference_text(points: &str) -> String {
    match v::sign(points) {
        0 => "you did the same".into(),
        s => format!(
            "you did {} points {}",
            trim(points.trim_start_matches('-')),
            if s > 0 { "better" } else { "worse" }
        ),
    }
}

/// "after $6,000.00 you added" (the web's `addedText`).
pub(super) fn added_text(added: &str, currency: &str) -> String {
    let amount = v::money(Some(added.trim_start_matches('-')), currency);
    match v::sign(added) {
        0 => "with no money added".into(),
        1 => format!("after {amount} you added"),
        _ => format!("after {amount} you took out"),
    }
}

/// A step of "where the change came from" in words (the web's `STEP_LABELS`).
pub(super) fn step_label(kind: &str, period: &Value) -> String {
    match kind {
        "start" => format!("Value on {}", v::date(text(period, "opening_date"))),
        "end" => format!("Value on {}", v::date(text(period, "end"))),
        "joined" => "Accounts that joined or left tracking".into(),
        "added" => "Money you added, less withdrawals".into(),
        "market" => "Market gain".into(),
        "income" => "Dividends and other income".into(),
        "fees" => "Fees".into(),
        other => v::humanize(other),
    }
}

/// "60% VTI, 40% BND; today's target applied to the whole period" (the web's `targetMixText`).
fn target_mix_text(bench: &Value) -> String {
    let legs = rows(&bench["legs"])
        .iter()
        .map(|l| {
            format!(
                "{}% {}",
                trim(text(l, "weight")),
                l["symbol"].as_str().unwrap_or("?")
            )
        })
        .collect::<Vec<_>>()
        .join(", ");
    [legs, text(bench, "note").to_owned()]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("; ")
}

/// Each step's bar as fractions of the plot (left, width): a waterfall from the server's
/// amounts. Layout only; never shown as a number.
pub(super) fn step_spans(steps: &[Value]) -> Vec<(f32, f32)> {
    let amount = |s: &Value| text(s, "amount").parse::<Decimal>().unwrap_or_default();
    let mut run = Decimal::ZERO;
    let spans: Vec<(Decimal, Decimal)> = steps
        .iter()
        .map(|s| {
            let a = amount(s);
            let base = matches!(text(s, "kind"), "start" | "end");
            let lo = if base {
                Decimal::ZERO
            } else if a >= Decimal::ZERO {
                run
            } else {
                run + a
            };
            run = if base { a } else { run + a };
            (lo, if base { a } else { lo + a.abs() })
        })
        .collect();
    let top = spans.iter().map(|s| s.1).fold(Decimal::ONE, Decimal::max) * Decimal::new(102, 2);
    let bottom = spans.iter().map(|s| s.0).fold(Decimal::ZERO, Decimal::min);
    let span = top - bottom;
    let at = |x: Decimal| ((x - bottom) / span).to_f32().unwrap_or(0.);
    spans
        .iter()
        .map(|(lo, hi)| (at(*lo), (at(*hi) - at(*lo)).max(0.004)))
        .collect()
}

/// What the benchmark "+ Add" menu offers.
#[derive(Clone, Debug)]
pub(super) struct AddBenchmark(String);

pub(super) struct PerfState {
    /// `GET /prices/status`: the configured benchmarks; whether the person is an administrator.
    prices: Value,
    admin: bool,
    /// Kept by Back and Forward (`Page::save_view`).
    pub(super) custom: bool,
    start: Option<Entity<DateField>>,
    end: Option<Entity<DateField>>,
    menu: Option<Menu<AddBenchmark>>,
    probes: Probes,
    steps: ListFocus,
    rows: ListFocus,
}

impl PerfState {
    pub fn new(cx: &mut App) -> Self {
        PerfState {
            prices: Value::Null,
            admin: false,
            custom: false,
            start: None,
            end: None,
            menu: None,
            probes: Probes::default(),
            steps: ListFocus::new(cx),
            rows: ListFocus::new(cx),
        }
    }

    /// The tab is read again after an outage: benchmarks that did not arrive are, too.
    pub fn read_again(&mut self) {
        if rows(&self.prices["benchmarks"]).is_empty() {
            self.prices = Value::Null;
        }
    }
}

impl InvestmentsPage {
    /// The configured benchmarks and the person's scopes, read once.
    pub(super) fn perf_load(&mut self, cx: &mut Context<Self>) {
        if self.view.tab != Tab::Performance || !self.perf.prices.is_null() {
            return;
        }
        let Some(api) = self.state.read(cx).api.clone() else {
            return;
        };
        let rx = crate::net::spawn(async move {
            let prices = api.get_json::<Value>("/prices/status").await.ok();
            let me = api.get_json::<Value>("/auth/me").await.ok();
            (prices, me)
        });
        cx.spawn(async move |this, cx| {
            let Ok((prices, me)) = rx.recv().await else {
                return;
            };
            this.update(cx, |p, cx| {
                p.perf.prices = prices.unwrap_or_else(|| json!({"benchmarks": []}));
                p.perf.admin = me.is_some_and(|m| rows(&m["scopes"]).iter().any(|s| s == "admin"));
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// The benchmarks shown: the person's choice, else the answer's.
    fn chosen_benchmarks(&self) -> Vec<String> {
        if !self.view.benchmark.is_empty() {
            return self
                .view
                .benchmark
                .split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty() && *s != "none")
                .map(str::to_owned)
                .collect();
        }
        self.data
            .as_ref()
            .map(|d| {
                rows(&d["benchmarks"])
                    .iter()
                    .map(|b| text(b, "symbol").to_owned())
                    .collect()
            })
            .unwrap_or_default()
    }

    fn set_benchmarks(&mut self, list: Vec<String>, cx: &mut Context<Self>) {
        self.view.benchmark = if list.is_empty() {
            "none".into()
        } else {
            list.join(",")
        };
        self.change(cx)
    }

    fn open_add_benchmark(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let shown = self.chosen_benchmarks();
        let mut options: Vec<String> = rows(&self.perf.prices["benchmarks"])
            .iter()
            .map(|b| text(b, "symbol").to_owned())
            .collect();
        if symbol(&self.route).is_none() {
            options.push(TARGET_MIX.into());
        }
        let items: Vec<Item<AddBenchmark>> = options
            .into_iter()
            .filter(|s| !shown.contains(s))
            .enumerate()
            .map(|(i, s)| {
                Item::new(
                    AddBenchmark(s.clone()),
                    format!("bench-{i}"),
                    benchmark_label(&s),
                )
            })
            .collect();
        if items.is_empty() {
            return;
        }
        let at = self
            .perf
            .probes
            .borrow()
            .get("add")
            .copied()
            .map(At::Below)
            .unwrap_or(At::Pointer(window.mouse_position()));
        self.perf.menu =
            Some(Menu::open(items, at, window, cx).named("bench-menu", "Compare with"));
        cx.notify();
    }

    fn close_bench_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(m) = self.perf.menu.take() {
            m.close(&self.focus, window, cx);
        }
        cx.notify();
    }

    /// The date fields of Custom, made when first shown.
    fn custom_fields(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.perf.start.is_some() {
            return;
        }
        let today = self
            .data
            .as_ref()
            .map(|d| text(&d["period"], "end").to_owned())
            .unwrap_or_default();
        let make = |label: &str, value: &str, window: &mut Window, cx: &mut Context<Self>| {
            let value = (!value.is_empty()).then(|| value.to_owned());
            let today = today.clone();
            let label = label.to_owned();
            cx.new(|cx| {
                let mut f = DateField::new(label, value, &today, window, cx);
                f.placeholder("Any date", window, cx);
                f
            })
        };
        let start = make("From", &self.view.start.clone(), window, cx);
        let end = make("To", &self.view.end.clone(), window, cx);
        cx.subscribe(&start, |p, _, DateFieldEvent::Changed(day), cx| {
            p.view.start = day.clone().unwrap_or_default();
            p.change(cx)
        })
        .detach();
        cx.subscribe(&end, |p, _, DateFieldEvent::Changed(day), cx| {
            p.view.end = day.clone().unwrap_or_default();
            p.change(cx)
        })
        .detach();
        self.perf.start = Some(start);
        self.perf.end = Some(end);
    }

    /// The period: the segmented control, Custom and its dates, and the dates the answer covers.
    pub(super) fn period_bar(
        &mut self,
        with_custom: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let custom = with_custom
            && (self.perf.custom || !self.view.start.is_empty() || !self.view.end.is_empty());
        let current = if self.view.start.is_empty() {
            PERIODS
                .iter()
                .find(|(k, _)| *k == self.view.period)
                .map(|(k, _)| *k)
                .unwrap_or("1y")
        } else {
            ""
        };
        let mut options: Vec<(&str, &str)> = PERIODS.to_vec();
        if current.is_empty() {
            options.push(("", "Custom dates"));
        }
        let mut bar = toolbar().child(controls::segmented(
            "investment-period",
            &options,
            current,
            controls::chosen(cx, |p: &mut Self, key: &str, _, cx| {
                if key.is_empty() {
                    return;
                }
                p.view.period = key.into();
                p.view.start.clear();
                p.change(cx)
            }),
        ));
        if with_custom {
            bar = bar.child(
                controls::toggle_chip("investment-custom", "Custom", custom).on_press(ui::pressed(
                    cx,
                    move |p, _, cx| {
                        if custom {
                            p.perf.custom = false;
                            let had = !p.view.start.is_empty() || !p.view.end.is_empty();
                            p.view.start.clear();
                            p.view.end.clear();
                            p.perf.start = None;
                            p.perf.end = None;
                            if had {
                                p.change(cx)
                            }
                        } else {
                            p.perf.custom = true;
                        }
                        cx.notify()
                    },
                )),
            );
        }
        if custom {
            self.custom_fields(window, cx);
            if let (Some(s), Some(e)) = (&self.perf.start, &self.perf.end) {
                bar = bar
                    .child(div().w(rems(10.)).child(s.clone()))
                    .child(note("to", cx))
                    .child(div().w(rems(10.)).child(e.clone()));
            }
        }
        if let Some(period) = self.data.as_ref().map(|d| d["period"].clone())
            && period.is_object()
        {
            bar = bar.child(
                note(
                    format!(
                        "{} – {}",
                        v::date(text(&period, "start")),
                        v::date(text(&period, "end"))
                    ),
                    cx,
                )
                .text_xs(),
            );
        }
        bar
    }

    /// "Compare with": a chip per benchmark (up to two) and "+ Add".
    fn benchmark_chips(&self, d: &Value, cx: &Context<Self>) -> Div {
        let palette = Palette::new(&tokens(cx));
        let shown = self.chosen_benchmarks();
        let mut chips = toolbar().child(note("Compare with", cx));
        for (k, symbol) in shown.iter().enumerate() {
            let answer = rows(&d["benchmarks"])
                .iter()
                .find(|b| b["symbol"] == *symbol);
            let hint = answer
                .filter(|a| *symbol == TARGET_MIX && !a["end_value"].is_null())
                .map(target_mix_text);
            let colour =
                palette.asset_class(["international_stocks", "bonds", "real_estate"][k % 3]);
            let rest: Vec<String> = shown.iter().filter(|s| *s != symbol).cloned().collect();
            let label = benchmark_label(symbol);
            let mut name = div().id(format!("bench-chip-{k}")).child(label.clone());
            if let Some(h) = hint {
                name = name.tab_stop(true).tooltip(move |w, cx| {
                    gpui_component::tooltip::Tooltip::new(h.clone()).build(w, cx)
                });
            }
            chips = chips.child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .pl_2()
                    .rounded_md()
                    .border_1()
                    .border_color(hsla(tokens(cx).border))
                    .text_xs()
                    .child(div().size(px(8.)).rounded_full().bg(colour))
                    .child(name)
                    .child(
                        controls::button(format!("bench-remove-{k}"), "×", Kind::Quiet)
                            .accessibility_label(format!(
                                "Stop comparing with {}",
                                if symbol == TARGET_MIX {
                                    TARGET_MIX_NAME
                                } else {
                                    symbol.as_str()
                                }
                            ))
                            .on_press(ui::pressed(cx, move |p, _, cx| {
                                p.set_benchmarks(rest.clone(), cx)
                            })),
                    ),
            );
        }
        if shown.len() < 2 {
            chips = chips.child(
                div()
                    .relative()
                    .child(probe(&self.perf.probes, "add".into()))
                    .child(
                        controls::button("bench-add", "+ Add", Kind::Standard)
                            .accessibility_label("Add a benchmark to compare with")
                            .aria_expanded(self.perf.menu.is_some())
                            .on_press(ui::pressed(cx, |p, w, cx| p.open_add_benchmark(w, cx))),
                    ),
            );
        }
        chips
    }

    /// Why a benchmark shown has no figures, in a sentence (decision 374), with the way to
    /// Market data or the Allocation tab.
    fn benchmark_notes(&self, d: &Value, cx: &Context<Self>) -> Vec<Div> {
        let scope = if let Some(id) = account(&self.route) {
            self.state
                .read(cx)
                .session
                .account(id)
                .map(|a| a.name.clone())
                .unwrap_or_else(|| "this account".into())
        } else if !self.view.group.is_empty() {
            v::humanize(&self.view.group)
        } else {
            "All accounts".into()
        };
        let market = |id: String, words: String, admin: bool, cx: &Context<Self>| {
            let mut line = toolbar().text_sm().child(words);
            if admin {
                line = line.child(controls::link(id, "Settings › Market data").on_press(
                    ui::pressed(cx, |_, w, cx| {
                        shell::navigate(
                            Route::Settings {
                                section: "market-data".into(),
                            },
                            w,
                            cx,
                        )
                    }),
                ));
            }
            line
        };
        let mut out = vec![];
        for (k, b) in rows(&d["benchmarks"]).iter().enumerate() {
            let symbol = text(b, "symbol");
            let reason = b["reason"].as_str().or(b["return"]["reason"].as_str());
            if symbol == TARGET_MIX {
                if !b["end_value"].is_null() {
                    out.push(note(
                        format!("{TARGET_MIX_NAME}: {}.", target_mix_text(b)),
                        cx,
                    ));
                } else if reason == Some("no_target") {
                    out.push(
                        toolbar()
                            .text_sm()
                            .child(format!("No target mix for {scope}."))
                            .child(
                                controls::link("bench-allocation", "Set one on the Allocation tab")
                                    .on_press(ui::pressed(cx, |p, _, cx| {
                                        p.view.tab = Tab::Allocation;
                                        p.change(cx)
                                    })),
                            ),
                    );
                } else if reason == Some("no_class_benchmark") {
                    let classes = rows(&b["legs"])
                        .iter()
                        .filter(|l| l["symbol"].is_null())
                        .map(|l| class_label(text(l, "class")))
                        .collect::<Vec<_>>()
                        .join(" and ");
                    out.push(if self.perf.admin {
                        market(format!("bench-market-{k}"), format!("Set an ETF for {classes} in"), true, cx)
                    } else {
                        note(
                            format!("No ETF is set for {classes}: ask an admin to set one in Settings → Market data."),
                            cx,
                        )
                    });
                } else if reason == Some("scope_only") {
                    out.push(note(
                        format!("{TARGET_MIX_NAME} compares a whole scope, not a row, a holding or a lot."),
                        cx,
                    ));
                }
            } else if b["return"]["value"].is_null() && reason.is_some() {
                // A benchmark without figures: why, and where its prices are set.
                let why = reason_text(reason);
                let words = if matches!(reason, Some("no_provider" | "no_closes" | "pending"))
                    && self.perf.admin
                {
                    format!("{}: {why}. Its prices are set in", benchmark_label(symbol))
                } else {
                    format!("{}: {why}.", benchmark_label(symbol))
                };
                out.push(market(
                    format!("bench-market-{k}"),
                    words,
                    self.perf.admin
                        && matches!(reason, Some("no_provider" | "no_closes" | "pending")),
                    cx,
                ));
            }
        }
        out
    }

    /// The Performance tab.
    pub(super) fn perf_body(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let unit = self.currency(cx);
        let wide = self.body_rems(window) >= super::tax::WIDE;
        let period = self.period_bar(true, window, cx);
        let mut body = div().flex().flex_col().gap_4();
        let Some(d) = self.data.clone() else {
            return body
                .child(period)
                .children(self.loading("Loading performance…", cx))
                .into_any_element();
        };
        body = body.child(
            toolbar()
                .justify_between()
                .child(period)
                .child(self.benchmark_chips(&d, cx)),
        );
        let fig = &d["figures"];
        if fig.is_object() {
            let bench = rows(&d["benchmarks"]).first();
            let mut tiles = div().flex().flex_wrap().gap_3();
            tiles = tiles
                .child(tile(
                    "perf-gain",
                    "Your gain",
                    v::money_signed(text(fig, "gain"), &unit),
                    Some(tone(fig["gain"].as_str(), cx)),
                    added_text(text(fig, "money_added"), &unit),
                    cx,
                ))
                .child(tile(
                    "perf-return",
                    "Your return",
                    rate_text(&fig["your_return"]),
                    Some(tone(fig["your_return"]["value"].as_str(), cx)),
                    if fig["your_return"]["value"].is_null() {
                        reason_text(fig["your_return"]["reason"].as_str()).to_string()
                    } else {
                        "on the money you had invested".into()
                    },
                    cx,
                ));
            tiles = tiles.child(match bench {
                Some(b) => tile(
                    "perf-benchmark",
                    benchmark_label(text(b, "symbol")),
                    rate_text(&b["return"]),
                    None,
                    match b["difference_points"].as_str() {
                        Some(p) => difference_text(p),
                        None if b["return"]["value"].is_null() => {
                            reason_text(b["reason"].as_str().or(b["return"]["reason"].as_str()))
                                .into()
                        }
                        None if b["price_only"] == true => "price only".into(),
                        None => String::new(),
                    },
                    cx,
                ),
                None => tile(
                    "perf-benchmark",
                    "Against the market",
                    v::MISSING,
                    None,
                    "add something to compare with",
                    cx,
                ),
            });
            body = body.child(tiles);
        }
        body = body.children(self.benchmark_notes(&d, cx));
        if let Some(plot) = self.plot.clone() {
            body = body.child(ui::surface(cx).child(plot));
        }
        if !rows(&d["steps"]).is_empty() {
            body = body.child(self.steps_card(&d, &unit, window, cx));
        }
        let uncategorized = &fig["uncategorized"];
        if uncategorized["rows"].as_u64().unwrap_or_default() > 0 {
            // Not on the web's page: kept from this app's earlier page, as one line.
            body = body.child(
                note(
                    format!(
                        "Counted as return: {} (money in {}, money out {}).",
                        v::plural(
                            uncategorized["rows"].as_i64().unwrap_or_default(),
                            "uncategorized transaction",
                            "uncategorized transactions"
                        ),
                        v::money(uncategorized["money_in"].as_str(), &unit),
                        v::money(uncategorized["money_out"].as_str(), &unit)
                    ),
                    cx,
                )
                .text_xs(),
            );
        }
        if symbol(&self.route).is_none() {
            body = body.child(self.breakdown_card(&d, &unit, wide, window, cx));
        } else if d["holding"].is_object() {
            body = body.child(self.holding_return(&d["holding"], &d, &unit, cx));
        }
        let menu = self.perf.menu.as_ref().map(|m| {
            m.render(
                window,
                cx,
                |p: &mut Self, AddBenchmark(symbol), _, cx| {
                    p.perf.menu = None;
                    let mut list = p.chosen_benchmarks();
                    list.push(symbol);
                    p.set_benchmarks(list, cx)
                },
                |p, w, cx| p.close_bench_menu(w, cx),
                |p| p.perf.menu.as_mut(),
            )
        });
        body.children(menu).into_any_element()
    }

    /// "Where the change came from": the server's steps, which add up to the cent, each with
    /// its bar; the value at the end is the total row.
    fn steps_card(
        &mut self,
        d: &Value,
        unit: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let steps = rows(&d["steps"]);
        let spans = step_spans(steps);
        let t = tokens(cx);
        let narrow = self.body_rems(window) < super::tax::NARROW;
        let mut columns = vec![Column::words("step", "", rems(18.))];
        if !narrow {
            columns.push(Column::fill("bar", ""));
        }
        columns.push(Column::amount("amount", "Amount"));
        let mut list = vec![];
        for (ix, (step, (left, width))) in steps.iter().zip(spans).enumerate() {
            let kind = text(step, "kind");
            let base = matches!(kind, "start" | "end");
            let amount = text(step, "amount");
            let label = step_label(kind, &d["period"]);
            let shown = if base {
                v::money(Some(amount), unit)
            } else {
                v::money_signed(amount, unit)
            };
            let fill = if base {
                hsla(t.border)
            } else if matches!(kind, "joined" | "added") {
                hsla(t.text_secondary)
            } else if v::sign(amount) >= 0 {
                hsla(t.positive)
            } else {
                hsla(t.negative)
            };
            let bar = div()
                .relative()
                .w_full()
                .h(px(12.))
                .rounded_sm()
                .bg(hsla(t.surface))
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .left(relative(left))
                        .w(relative(width))
                        .rounded_sm()
                        .bg(fill),
                );
            let figure = div()
                .when(base, |d| d.font_weight(gpui::FontWeight::SEMIBOLD))
                .when(matches!(kind, "market" | "income" | "fees"), |d| {
                    d.text_color(tone(Some(amount), cx))
                })
                .child(shown.clone());
            let row = if kind == "end" {
                Row::total(format!("step-{ix}"), format!("{label}, {shown}"))
            } else {
                Row::item(format!("step-{ix}"), format!("{label}, {shown}"))
            };
            list.push(
                row.cell(div().truncate().child(label))
                    .when(!narrow, |r| r.cell(bar))
                    .cell(figure)
                    .on_press(Rc::new(ui::pressed(cx, move |p, w, cx| {
                        p.perf.steps.row = Some(ix);
                        w.focus(&p.perf.steps.handle, cx);
                        cx.notify()
                    }))),
            );
        }
        let n = steps.len();
        let focused = self.perf.steps.shown(n, window);
        let here = self.perf.steps.handle.is_focused(window);
        let table = Table::new("perf-steps", "Where the change came from", columns)
            .rows(list)
            .focused(focused)
            .track_focus(&self.perf.steps.handle)
            .end_width(rems(0.))
            .render(window, cx)
            .rounded_md()
            .border_2()
            .border_color(ui::focus_border(here, cx));
        ui::surface(cx)
            .child(card_heading(
                "perf-steps-heading",
                "Where the change came from",
            ))
            .child(list_keys(table, n, cx, |p| &mut p.perf.steps))
    }

    /// "Who did the work": the period's figures by account, holding, tax type or asset class,
    /// and the scope's total.
    fn breakdown_card(
        &mut self,
        d: &Value,
        unit: &str,
        wide: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let options: Vec<(&str, &str)> = if account(&self.route).is_some() {
            BREAKDOWNS
                .iter()
                .filter(|(k, _)| matches!(*k, "holding" | "asset_class"))
                .copied()
                .collect()
        } else {
            BREAKDOWNS.to_vec()
        };
        let by = options
            .iter()
            .find(|(k, _)| *k == self.view.grouping)
            .map(|(k, _)| *k)
            .unwrap_or(options[0].0);
        let bench = rows(&d["benchmarks"]).first();
        let blend = bench.is_some_and(|b| b["symbol"] == TARGET_MIX);
        let vs_title = match bench {
            Some(b) if b["symbol"] == TARGET_MIX => format!("vs {TARGET_MIX_NAME}"),
            Some(b) => format!("vs {}", text(b, "symbol")),
            None => "vs benchmark".into(),
        };
        let mut columns = vec![Column::fill("name", "Name")];
        if wide {
            columns.extend([
                Column::amount("start", "Start value"),
                Column::amount("added", "You added"),
            ]);
        }
        columns.extend([
            Column::amount("gain", "Gain"),
            Column::number("return", "Your return", rems(7.)),
        ]);
        if wide {
            columns.push(Column::number("vs", vs_title, rems(7.)));
        }
        columns.push(Column::amount("end", "Value now"));
        let palette = Palette::new(&tokens(cx));
        let muted = hsla(tokens(cx).text_secondary);
        let added = |added: &str, joined: Option<&str>, cx: &App| {
            let joined = joined.filter(|j| v::sign(j) != 0);
            let mut cell = div()
                .flex()
                .flex_col()
                .items_end()
                .text_color(hsla(tokens(cx).text_secondary));
            if v::sign(added) != 0 {
                cell = cell.child(v::money_signed(added, unit));
            } else if joined.is_none() {
                cell = cell.child(v::MISSING);
            }
            if let Some(j) = joined {
                cell = cell.child(div().text_xs().child(format!(
                    "{} {}",
                    v::money_signed(j, unit),
                    if v::sign(j) > 0 { "joined" } else { "left" }
                )));
            }
            cell
        };
        let rate = |r: &Value, reason: Option<&str>, cx: &App| {
            if r["value"].is_null() {
                div()
                    .text_color(hsla(tokens(cx).text_secondary))
                    .child(v::MISSING)
                    .child(
                        div()
                            .text_xs()
                            .child(reason_text(reason.or(r["reason"].as_str()))),
                    )
            } else {
                div()
                    .text_color(tone(r["value"].as_str(), cx))
                    .child(rate_text(r))
            }
        };
        let rows_list = rows(&d["rows"]).to_vec();
        let mut list = vec![];
        for (ix, row) in rows_list.iter().enumerate() {
            let kind = text(row, "kind");
            let key = text(row, "key").to_owned();
            let name_words = match kind {
                "tax_treatment" => v::choice(v::TAX_TREATMENTS, Some(&key)),
                "asset_class" => class_label(&key),
                _ => text(row, "name").to_owned(),
            };
            let name: AnyElement = match kind {
                "account" => {
                    let (id, n) = (key.clone(), text(row, "name").to_owned());
                    div()
                        .flex()
                        .items_baseline()
                        .gap_2()
                        .child(
                            controls::link(format!("perf-row-{ix}-link"), n.clone()).on_press(
                                ui::pressed(cx, move |_, w, cx| {
                                    shell::navigate(
                                        Route::Account {
                                            id: id.clone(),
                                            name: n.clone(),
                                        },
                                        w,
                                        cx,
                                    )
                                }),
                            ),
                        )
                        .when_some(row["since"].as_str(), |d, s| {
                            d.child(
                                div()
                                    .text_xs()
                                    .text_color(muted)
                                    .child(format!("since {}", v::month(&s[..s.len().min(7)]))),
                            )
                        })
                        .into_any_element()
                }
                "holding" => {
                    let symbol_el: AnyElement = match row["account_id"].as_str() {
                        Some(acct) => self
                            .holding_link(format!("perf-row-{ix}-link"), acct, &key, cx)
                            .into_any_element(),
                        None => div()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(key.clone())
                            .into_any_element(),
                    };
                    div()
                        .flex()
                        .items_baseline()
                        .gap_2()
                        .min_w_0()
                        .child(symbol_el)
                        .when(text(row, "name") != key, |d| {
                            d.child(
                                div()
                                    .text_xs()
                                    .text_color(muted)
                                    .truncate()
                                    .child(text(row, "name").to_owned()),
                            )
                        })
                        .into_any_element()
                }
                "asset_class" => div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .size(px(10.))
                            .rounded_sm()
                            .bg(palette.asset_class(&key)),
                    )
                    .child(name_words.clone())
                    .into_any_element(),
                "other" => div()
                    .text_color(muted)
                    .child(name_words.clone())
                    .into_any_element(),
                _ => div().child(name_words.clone()).into_any_element(),
            };
            let uncompared = kind == "other" || (kind == "asset_class" && key == "cash");
            let vs: AnyElement = if uncompared {
                div().into_any_element()
            } else if blend || bench.is_none() {
                div().text_color(muted).child(v::MISSING).into_any_element()
            } else {
                match row["vs_benchmark_points"].as_str() {
                    Some(p) => div()
                        .text_color(tone(Some(p), cx))
                        .child(points_text(Some(p)))
                        .into_any_element(),
                    // Why it is unknown is the sentence above the chart.
                    None => div().text_color(muted).child(v::MISSING).into_any_element(),
                }
            };
            let label = format!(
                "{name_words}, gain {}, value now {}",
                v::money_signed(text(row, "gain"), unit),
                v::money(row["end_value"].as_str(), unit)
            );
            let r = Row::item(format!("perf-row-{ix}"), label)
                .cell(name)
                .when(wide, |r| {
                    r.cell(money_cell(row["start_value"].as_str(), unit, cx))
                        .cell(added(text(row, "money_added"), row["joined"].as_str(), cx))
                })
                .cell(gain(row["gain"].as_str(), unit, cx))
                .cell(rate(&row["return"], row["reason"].as_str(), cx))
                .when(wide, |r| r.cell(vs))
                .cell(money_cell(row["end_value"].as_str(), unit, cx))
                .on_press(Rc::new(ui::pressed(cx, move |p, w, cx| {
                    p.perf.rows.row = Some(ix);
                    w.focus(&p.perf.rows.handle, cx);
                    cx.notify()
                })));
            list.push(r);
        }
        let fig = &d["figures"];
        if fig.is_object() {
            let vs = bench
                .and_then(|b| b["difference_points"].as_str())
                .map_or(v::MISSING.to_string(), |p| points_text(Some(p)));
            list.push(
                Row::total("perf-total", "Total")
                    .cell(div().font_weight(gpui::FontWeight::SEMIBOLD).child("Total"))
                    .when(wide, |r| {
                        r.cell(money_cell(fig["start_value"].as_str(), unit, cx))
                            .cell(added(text(fig, "money_added"), fig["joined"].as_str(), cx))
                    })
                    .cell(gain(fig["gain"].as_str(), unit, cx))
                    .cell(rate(&fig["your_return"], None, cx))
                    .when(wide, |r| r.cell(div().child(vs)))
                    .cell(money_cell(fig["end_value"].as_str(), unit, cx)),
            );
        }
        let n = rows_list.len();
        let focused = self.perf.rows.shown(n, window);
        let here = self.perf.rows.handle.is_focused(window);
        let empty = if by == "holding" {
            "No holdings in this period."
        } else {
            "Nothing to break down in this period."
        };
        let table = Table::new("perf-rows", "Who did the work", columns)
            .rows(list)
            .focused(focused)
            .track_focus(&self.perf.rows.handle)
            .empty(empty)
            .end_width(rems(0.))
            .render(window, cx)
            .rounded_md()
            .border_2()
            .border_color(ui::focus_border(here, cx));
        let table = list_keys(table, n, cx, |p| &mut p.perf.rows)
            .on_action(cx.listener(|p, _: &OpenItem, w, cx| p.open_breakdown_row(w, cx)));
        let mut header = toolbar()
            .justify_between()
            .child(card_heading("perf-rows-heading", "Who did the work"));
        if options.len() > 1 {
            header = header.child(controls::segmented(
                "perf-breakdown",
                &options,
                by,
                controls::chosen(cx, |p: &mut Self, key: &str, _, cx| {
                    p.view.grouping = key.into();
                    p.perf.rows.row = None;
                    p.change(cx)
                }),
            ));
        }
        let mut card = ui::surface(cx).child(header).child(table);
        if blend {
            card = card.child(
                note("The target mix compares the whole scope, not each row.", cx).text_xs(),
            );
        }
        card
    }

    /// Enter on a row of "Who did the work": its account or holding.
    fn open_breakdown_row(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(d) = self.data.clone() else { return };
        let list = rows(&d["rows"]);
        let Some(row) = self
            .perf
            .rows
            .shown(list.len(), window)
            .and_then(|ix| list.get(ix))
        else {
            return;
        };
        match text(row, "kind") {
            "account" => shell::navigate(
                Route::Account {
                    id: text(row, "key").into(),
                    name: text(row, "name").into(),
                },
                window,
                cx,
            ),
            "holding" => {
                if let Some(acct) = row["account_id"].as_str() {
                    self.open_holding(acct.into(), text(row, "key").into(), window, cx)
                }
            }
            _ => {}
        }
    }

    /// A holding's own return on its page: what it gained, its return and the benchmark's.
    fn holding_return(&self, h: &Value, d: &Value, unit: &str, cx: &Context<Self>) -> Div {
        let mut facts = vec![];
        if let Some(g) = h["gain_on_it"].as_str() {
            facts.push(format!("Gain on it {}", v::money_signed(g, unit)));
        }
        if h["return"].is_object() {
            facts.push(format!("Return {}", rate_text(&h["return"])));
        }
        if h["security_return"].is_object() {
            facts.push(format!(
                "Price and dividends {}",
                rate_text(&h["security_return"])
            ));
        }
        if let Some(p) = h["paid_out"].as_str() {
            facts.push(format!("Dividends paid {}", v::money(Some(p), unit)));
        }
        if let Some(b) = rows(&d["benchmarks"]).first() {
            facts.push(format!(
                "{} {}",
                benchmark_label(text(b, "symbol")),
                rate_text(&h["benchmark_return"])
            ));
            facts.push(points_text(h["security_vs_benchmark_points"].as_str()));
        }
        if let Some(r) = h["reason"].as_str() {
            facts.push(reason_text(Some(r)).to_string());
        }
        let mut card = ui::surface(cx)
            .child(card_heading("perf-holding", "Holding return"))
            .child(div().text_sm().child(facts.join(" · ")));
        for change in rows(&h["changes"]) {
            card = card.child(note(
                format!(
                    "{} · {}",
                    v::date(text(change, "date")),
                    v::money_signed(text(change, "amount"), unit)
                ),
                cx,
            ));
        }
        card
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn benchmarks_and_rates_in_the_webs_words() {
        assert_eq!(benchmark_label("SPY"), "S&P 500 (SPY)");
        assert_eq!(benchmark_label("EXFD"), "EXFD");
        assert_eq!(benchmark_label(TARGET_MIX), "Your target mix");
        assert_eq!(
            rate_text(&json!({"value":"23.7807","basis":"whole_period"})),
            "23.78%"
        );
        assert_eq!(
            rate_text(&json!({"value":"2.4","basis":"yearly"})),
            "2.40% a year"
        );
        assert_eq!(
            rate_text(&json!({"value":null,"reason":"no_provider"})),
            "—"
        );
        assert_eq!(reason_text(Some("no_provider")), "no market-data provider");
        assert_eq!(points_text(Some("1.30")), "+1.3 pts");
        assert_eq!(difference_text("-1.28"), "you did 1.28 points worse");
        assert_eq!(added_text("4874.52", "USD"), "after $4,874.52 you added");
        assert_eq!(added_text("0", "USD"), "with no money added");
    }

    #[test]
    fn where_the_change_came_from() {
        let period = json!({"opening_date":"2025-12-24","end":"2026-12-24"});
        assert_eq!(step_label("start", &period), "Value on Dec 24, 2025");
        assert_eq!(
            step_label("added", &period),
            "Money you added, less withdrawals"
        );
        let steps = json!([
            {"kind":"start","amount":"100"},
            {"kind":"added","amount":"50"},
            {"kind":"market","amount":"-30"},
            {"kind":"end","amount":"120"}
        ]);
        let spans = step_spans(rows(&steps));
        assert_eq!(spans.len(), 4);
        // The start bar starts at zero; the market loss ends where the added money ended.
        assert_eq!(spans[0].0, 0.0);
        let end_of_added = spans[1].0 + spans[1].1;
        assert!((spans[2].0 + spans[2].1 - end_of_added).abs() < 0.001);
        assert!(spans.iter().all(|(l, w)| *l >= 0.0 && l + w <= 1.0));
    }
}
