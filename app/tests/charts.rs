//! The chart kit (issue #6): every figure a chart shows is the read's, and every chart steps,
//! opens and speaks the same way. The synthetic reads in `app/src/charts/synthetic/` have the
//! server's response schema (they validate against purser's `BalanceChartOut`,
//! `NetWorthChartOut`, `SpendingChartOut` and `BudgetChartOut`).

use gpui::{AppContext as _, Entity, Focusable as _, Modifiers, TestAppContext, VisualTestContext};
use purser_desktop::appearance;
use purser_desktop::charts::model::{self, Card, Chart, scheduled_step};
use purser_desktop::charts::read::{BalanceQuery, Day, Money};
use purser_desktop::charts::source::{self, Request};
use purser_desktop::charts::{ChartEvent, ChartView, Opened, words};
use purser_desktop::commands;
use purser_desktop::config::Config;
use purser_desktop::report;
use purser_desktop::shell::state::AppState;
use std::cell::RefCell;
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::rc::Rc;

fn all_synthetic() -> Vec<(&'static str, Chart)> {
    let req = |account: &str| Request::Balance {
        account_id: account.into(),
        query: BalanceQuery::default_for("checking", false),
    };
    vec![
        ("balance", req("syn-checking").synthetic()),
        ("balance-card", req("syn-card").synthetic()),
        ("net-worth", Request::NetWorth { range: None }.synthetic()),
        (
            "spending",
            Request::spending_this_month(&Day::parse("2026-12-13").unwrap()).synthetic(),
        ),
        (
            "budget",
            Request::Budget {
                budget_id: "active".into(),
                period: None,
            }
            .synthetic(),
        ),
        ("balance-brokerage", req("syn-brokerage").synthetic()),
    ]
}

fn raw(name: &str) -> &'static str {
    match name {
        "balance" => source::SYNTHETIC_BALANCE,
        "balance-card" => source::SYNTHETIC_BALANCE_OWED,
        "net-worth" => source::SYNTHETIC_NET_WORTH,
        "spending" => source::SYNTHETIC_SPENDING,
        "budget" => source::SYNTHETIC_BUDGET,
        "balance-brokerage" => source::SYNTHETIC_BALANCE_BROKERAGE,
        _ => unreachable!(),
    }
}

/// Every way a read's decimal string may be shown: `$1,234.57`, `+$1,234.57`, `18.72%`,
/// `+18.72%`, and each whole number (shares, counts) as `55%`.
fn allowed(json: &serde_json::Value, out: &mut BTreeSet<String>) {
    match json {
        serde_json::Value::String(s) => {
            if let Some(m) = Money::parse(s) {
                out.insert(m.display());
                out.insert(words::signed(&m));
                out.insert(words::percent(&m));
                out.insert(m.display().trim_start_matches('-').to_string());
                // Whole units, as the budget bars and the gain label write them.
                out.insert(words::whole(&m, "USD"));
                out.insert(words::whole_signed(&m, "USD"));
            }
        }
        serde_json::Value::Number(n) => {
            out.insert(format!("{n}%"));
        }
        serde_json::Value::Array(a) => a.iter().for_each(|v| allowed(v, out)),
        serde_json::Value::Object(o) => o.values().for_each(|v| allowed(v, out)),
        _ => {}
    }
}

/// The amounts (`$…`) and percents (`…%`) in a piece of text, with their signs.
fn figures(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let b = text.as_bytes();
    let mut i = 0;
    while i < b.len() {
        let start = i;
        let mut j = i;
        if j < b.len() && (b[j] == b'-' || b[j] == b'+') {
            j += 1;
        }
        if j < b.len() && b[j] == b'$' {
            j += 1;
            let digits = j;
            while j < b.len() && (b[j].is_ascii_digit() || b[j] == b',' || b[j] == b'.') {
                j += 1;
            }
            let mut s = text[start..j].to_string();
            while s.ends_with('.') || s.ends_with(',') {
                s.pop();
            }
            if j > digits {
                out.push(s);
            }
            i = j.max(i + 1);
            continue;
        }
        if j < b.len()
            && b[j].is_ascii_digit()
            && (start == 0
                || !b[start - 1].is_ascii_alphanumeric()
                    && b[start - 1] != b'$'
                    && b[start - 1] != b','
                    && b[start - 1] != b'.')
        {
            while j < b.len() && (b[j].is_ascii_digit() || b[j] == b'.') {
                j += 1;
            }
            if j < b.len() && b[j] == b'%' {
                out.push(text[start..=j].to_string());
                i = j + 1;
                continue;
            }
        }
        i += 1;
    }
    out
}

fn every_text(chart: &Chart) -> Vec<String> {
    let mut texts = vec![chart.summary()];
    texts.extend(chart.notes());
    texts.extend(chart.could_dip().map(|(line, _)| line));
    texts.extend(
        chart
            .legend()
            .into_iter()
            .map(|k| format!("{} {}", k.label, k.hint)),
    );
    texts.extend(chart.tiles().into_iter().map(|t| {
        format!(
            "{} {} {}",
            t.label,
            t.value,
            t.detail.map(|d| d.0).unwrap_or_default()
        )
    }));
    texts.extend(chart.gain_label().map(|(label, _)| label));
    if let Chart::Budget(b) = chart {
        texts.extend(
            b.groups
                .iter()
                .flat_map(|g| &g.bars)
                .map(model::budget_amounts),
        );
    }
    for item in 0..10_000 {
        let Some(card) = chart.card(item) else { break };
        texts.push(card.spoken());
        texts.extend(card.rows.iter().map(|r| r.value.clone()));
    }
    texts
}

#[test]
fn every_number_shown_is_one_the_read_sent() {
    for (name, chart) in all_synthetic() {
        let json: serde_json::Value = serde_json::from_str(raw(name)).unwrap();
        let mut ok = BTreeSet::new();
        allowed(&json, &mut ok);
        let mut seen = 0;
        for text in every_text(&chart) {
            for f in figures(&text) {
                seen += 1;
                assert!(
                    ok.contains(&f),
                    "{name}: {f:?} in {text:?} is not a value of the read"
                );
            }
        }
        assert!(seen > 3, "{name}: too few figures checked ({seen})");
    }
}

#[test]
fn the_figure_checker_catches_a_made_up_amount() {
    let json: serde_json::Value = serde_json::from_str(raw("balance")).unwrap();
    let mut ok = BTreeSet::new();
    allowed(&json, &mut ok);
    assert!(!ok.contains("$1,000,000.01"));
    assert_eq!(
        figures("lowest $1,819.16 on Dec 18, 2026, -4.93% and 55%."),
        ["$1,819.16", "-4.93%", "55%"]
    );
}

fn balance() -> purser_desktop::charts::read::BalanceChart {
    serde_json::from_str(source::SYNTHETIC_BALANCE).unwrap()
}

#[test]
fn balance_card_and_summary_say_the_reads_figures() {
    let b = balance();
    let chart = Chart::Balance(b.clone());
    let lowest = b.tiles.lowest.as_ref().unwrap();
    let summary = chart.summary();
    assert!(summary.starts_with("Balance, past 3 months "), "{summary}");
    assert!(summary.contains(&format!(
        "lowest {} on {}, forecast",
        lowest.value.display(),
        words::day(&lowest.date)
    )));
    assert!(summary.contains("forecast next 30 days"));
    assert_eq!(
        summary,
        "Balance, past 3 months -$202.88 (-4.93%), forecast next 30 days, lowest $1,819.16 on \
         Dec 18, 2026, forecast. Falls below your $2,000.00 minimum on Dec 18, 2026. Select a day \
         to see it in the register. Press [ and ] to jump between scheduled days, Enter to keep a \
         day's card open."
    );
    let min = b.minimum_balance().unwrap();
    assert!(summary.contains(&format!("Falls below your {} minimum on", min.display())));

    // The extreme's card names it, with the read's value.
    let i = b.extreme().unwrap().index.unwrap();
    let card = chart.card(i).unwrap();
    assert_eq!(card.rows[0].value, b.points[i].value.display());
    assert!(card.rows.iter().any(|r| r.label == "Lowest on the chart"));
    // A banded forecast day shows its range.
    let banded = b.points.iter().position(|p| p.low.is_some()).unwrap();
    let card = chart.card(banded).unwrap();
    let p = &b.points[banded];
    assert!(card.rows.iter().any(|r| r.value
        == format!(
            "{} to {}",
            p.low.as_ref().unwrap().display(),
            p.high.as_ref().unwrap().display()
        )));
}

#[test]
fn steps_take_the_later_of_todays_two_points_and_start_today() {
    let b = balance();
    let chart = Chart::Balance(b.clone());
    let today = b.today_index().unwrap();
    assert_eq!(b.points[today].date, b.points[today + 1].date);
    let steps = chart.steps();
    assert!(!steps.contains(&today));
    assert!(steps.contains(&(today + 1)));
    assert_eq!(steps.len(), b.points.len() - 1);
    assert_eq!(chart.initial_item(), Some(today + 1));
    assert_eq!(chart.opened(today + 1), Some(Opened::Day(b.today.clone())));
}

#[test]
fn owed_charts_say_most_owed_and_the_limit() {
    let (_, chart) = all_synthetic().remove(1);
    let Chart::Balance(b) = &chart else { panic!() };
    assert!(b.owed);
    assert_eq!(chart.title(), "Amount owed");
    assert!(chart.summary().contains("most owed"));
    let limit = b.credit_limit.as_ref().unwrap().display();
    assert!(
        chart
            .notes()
            .iter()
            .any(|n| n == &format!("Goes over its {limit} credit limit on Dec 19, 2026."))
    );
}

#[test]
fn bars_step_through_every_category_and_open_it() {
    let (_, chart) = all_synthetic().remove(3);
    let Chart::Spending(s) = &chart else { panic!() };
    assert_eq!(chart.steps().len(), s.bars.len() + 1);
    assert_eq!(
        chart.opened(0),
        Some(Opened::Category(s.bars[0].key.clone()))
    );
    assert_eq!(chart.opened(s.bars.len()), Some(Opened::EverythingElse));
    let card: Card = chart.card(0).unwrap();
    assert_eq!(card.title, s.bars[0].name);
    assert_eq!(card.rows[0].value, s.bars[0].total.display());
    let (_, budget) = all_synthetic().remove(4);
    assert_eq!(
        budget.summary(),
        "Budget against actual, 2026-12, 4 spending lines, 1 over budget, 1 projected over"
    );
}

#[test]
fn words_format_without_working_anything_out() {
    let m = |s: &str| Money::parse(s).unwrap();
    assert_eq!(words::signed(&m("788.1200")), "+$788.12");
    assert_eq!(words::signed(&m("-202.88")), "-$202.88");
    assert_eq!(words::percent(&m("18.72")), "+18.72%");
    assert_eq!(words::percent(&m("-4.935")), "-4.94%");
    assert_eq!(words::percent(&m("0")), "0.00%");
    assert_eq!(words::share(Some(0), &m("3.10")).as_deref(), Some("<1%"));
    assert_eq!(words::share(Some(55), &m("1650")).as_deref(), Some("55%"));
    assert_eq!(words::share(None, &m("1")), None);
    assert!(Money::parse("1e5").is_none());
    assert!(Day::parse("2026-02-30").is_none());
    let d = Day::parse("2027-03-31").unwrap();
    let (a, b) = d.previous_month_to_date();
    assert_eq!((a.as_str(), b.as_str()), ("2027-02-01", "2027-02-28"));
    assert_eq!(d.month_start().as_str(), "2027-03-01");
}

#[test]
fn requests_ask_the_servers_paths() {
    let r = Request::Balance {
        account_id: "5b0c1f9e-2d0a-4c55-9a71-3f0f6c1e8a01".into(),
        query: BalanceQuery::default_for("checking", false),
    };
    assert_eq!(
        r.path(),
        "/accounts/5b0c1f9e-2d0a-4c55-9a71-3f0f6c1e8a01/charts/balance?history=3m&forecast=30"
    );
    assert_eq!(
        r.with_forecast(None).path(),
        "/accounts/5b0c1f9e-2d0a-4c55-9a71-3f0f6c1e8a01/charts/balance?history=3m"
    );
    assert_eq!(
        BalanceQuery::default_for("brokerage", false),
        BalanceQuery {
            history: Some("1y".into()),
            forecast: None
        }
    );
    assert_eq!(
        Request::spending_this_month(&Day::parse("2026-12-13").unwrap()).path(),
        "/charts/spending?start=2026-12-01&end=2026-12-13&limit=5&previous_start=2026-11-01&previous_end=2026-11-13"
    );
    assert_eq!(
        Request::NetWorth {
            range: Some("5y".into())
        }
        .path(),
        "/charts/net-worth?range=5y"
    );
    assert_eq!(
        Request::Budget {
            budget_id: "active".into(),
            period: Some("2026-12".into())
        }
        .path(),
        "/budgets/active/charts/actual?period=2026-12"
    );
}

// ---- the view, in-process ---------------------------------------------------------------------

struct Harness<'a> {
    chart: Entity<ChartView>,
    cx: &'a mut VisualTestContext,
    report: PathBuf,
    opened: Rc<RefCell<Vec<Opened>>>,
}

fn open_chart(cx: &mut TestAppContext, request: Request) -> Harness<'_> {
    let report = std::env::temp_dir().join(format!(
        "purser-charts-test-{}-{:?}.jsonl",
        std::process::id(),
        std::time::SystemTime::now()
    ));
    let _ = std::fs::remove_file(&report);
    let r = report.clone();
    cx.update(|cx| {
        gpui_component::init(cx);
        let bindings = commands::key_bindings(cx);
        cx.bind_keys(bindings);
        cx.set_global(report::Report::new(Some(r)));
        purser_desktop::live::init(cx);
        appearance::init(false, false, cx);
    });
    let slot: Rc<RefCell<Option<Entity<ChartView>>>> = Rc::default();
    let opened: Rc<RefCell<Vec<Opened>>> = Rc::default();
    let s = slot.clone();
    let o = opened.clone();
    let (_root, vcx) = cx.add_window_view(move |window, cx| {
        let state = cx.new(|_| {
            AppState::new(Config {
                synthetic: true,
                synthetic_rows: 10,
                watch_desktop: false,
                ..Config::default()
            })
        });
        let chart = cx.new(|cx| ChartView::new(request, state, cx));
        cx.subscribe(&chart, move |_, _, event, _| {
            if let ChartEvent::Opened(x) = event {
                o.borrow_mut().push(x.clone());
            }
        })
        .detach();
        let focus = chart.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
        *s.borrow_mut() = Some(chart.clone());
        gpui_component::Root::new(chart, window, cx)
    });
    vcx.run_until_parked();
    let chart = slot.borrow().clone().unwrap();
    Harness {
        chart,
        cx: vcx,
        report,
        opened,
    }
}

impl Harness<'_> {
    fn keys(&mut self, k: &str) {
        self.cx.simulate_keystrokes(k);
        self.cx.run_until_parked();
    }

    fn item(&mut self) -> Option<usize> {
        let c = self.chart.clone();
        self.cx.update(|_, cx| c.read(cx).item())
    }

    fn events(&self, kind: &str) -> Vec<serde_json::Value> {
        std::fs::read_to_string(&self.report)
            .unwrap_or_default()
            .lines()
            .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
            .filter(|e| e["event"] == kind)
            .map(|e| e["data"].clone())
            .collect()
    }
}

impl Drop for Harness<'_> {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.report);
    }
}

#[gpui::test]
fn keyboard_steps_days_and_enter_opens_one(cx: &mut TestAppContext) {
    let mut h = open_chart(
        cx,
        Request::Balance {
            account_id: "syn-checking".into(),
            query: BalanceQuery::default_for("checking", false),
        },
    );
    let b = balance();
    let today = b.today_index().unwrap() + 1;
    let loaded = h.events("chart_loaded");
    assert_eq!(loaded.len(), 1);
    assert_eq!(loaded[0]["summary"], Chart::Balance(b.clone()).summary());
    assert_eq!(h.item(), Some(today), "the focus starts on today");

    h.keys("right right");
    assert_eq!(h.item(), Some(today + 2));
    h.keys("left");
    assert_eq!(h.item(), Some(today + 1));
    // j/k and the arrows of a list step too; the history Today point is skipped.
    h.keys("k k");
    assert_eq!(h.item(), Some(today - 2));
    h.keys("j");
    assert_eq!(
        h.item(),
        Some(today),
        "today's history point is not a step of its own"
    );
    h.keys("down");
    assert_eq!(h.item(), Some(today + 1));
    h.keys("home");
    assert_eq!(h.item(), Some(0));
    h.keys("end");
    assert_eq!(h.item(), Some(b.points.len() - 1));
    h.keys("pageup");
    assert_eq!(h.item(), Some(b.points.len() - 8));

    // Each step says the day's card (what a screen reader hears).
    let step = h.events("chart_step").last().cloned().unwrap();
    let card = Chart::Balance(b.clone()).card(b.points.len() - 8).unwrap();
    assert_eq!(step["label"], card.spoken());

    h.keys("enter");
    assert_eq!(
        h.opened.borrow().last(),
        Some(&Opened::Day(b.points[b.points.len() - 8].date.clone()))
    );
    assert_eq!(h.events("chart_opened").len(), 1);
}

#[gpui::test]
fn the_pointer_opens_the_day_under_it(cx: &mut TestAppContext) {
    let mut h = open_chart(cx, Request::NetWorth { range: None });
    let bounds =
        h.cx.debug_bounds("chart-net-worth-days")
            .expect("the plot is drawn");
    // Point at the left edge: the first day.
    let at = bounds.origin + gpui::point(gpui::px(12.), bounds.size.height / 2.);
    h.cx.simulate_mouse_move(at, None, Modifiers::none());
    h.cx.run_until_parked();
    h.cx.simulate_click(at, Modifiers::none());
    h.cx.run_until_parked();
    let opened = h.opened.borrow().last().cloned();
    let Chart::NetWorth(n) = Request::NetWorth { range: None }.synthetic() else {
        panic!()
    };
    assert_eq!(opened, Some(Opened::Day(n.points[0].date.clone())));
    assert_eq!(h.item(), Some(0));
    assert_eq!(h.opened.borrow().len(), 1, "one click opens the day once");
}

#[gpui::test]
fn a_range_switch_asks_again(cx: &mut TestAppContext) {
    let h = open_chart(cx, Request::NetWorth { range: None });
    let b =
        h.cx.debug_bounds("chart-net-worth-history-5y")
            .expect("the 5Y button is drawn");
    h.cx.simulate_click(b.center(), Modifiers::none());
    h.cx.run_until_parked();
    let loaded = h.events("chart_loaded");
    assert_eq!(loaded.len(), 2);
    assert_eq!(loaded[1]["path"], "/charts/net-worth?range=5y");
}

#[gpui::test]
fn bar_charts_step_through_their_bars(cx: &mut TestAppContext) {
    let mut h = open_chart(
        cx,
        Request::spending_this_month(&Day::parse("2026-12-13").unwrap()),
    );
    assert_eq!(h.item(), Some(0));
    h.keys("down down enter");
    let Chart::Spending(s) =
        Request::spending_this_month(&Day::parse("2026-12-13").unwrap()).synthetic()
    else {
        panic!()
    };
    assert_eq!(
        h.opened.borrow().last(),
        Some(&Opened::Category(s.bars[2].key.clone()))
    );
}

#[gpui::test]
fn on_the_account_page_a_chart_day_filters_the_register_and_is_the_anchor(cx: &mut TestAppContext) {
    use purser_desktop::agent::api::Mode;
    use purser_desktop::config::StartPage;
    use purser_desktop::shell::{self, Shell};
    let report = std::env::temp_dir().join(format!(
        "purser-charts-shell-{}-{:?}.jsonl",
        std::process::id(),
        std::time::SystemTime::now()
    ));
    cx.update(|cx| {
        gpui_component::init(cx);
        let bindings = commands::key_bindings(cx);
        cx.bind_keys(bindings);
    });
    let config = Config {
        synthetic: true,
        synthetic_rows: 400,
        start: Some(StartPage::AccountNamed("Everyday Checking".into())),
        report: Some(report.clone()),
        watch_desktop: false,
        ..Config::default()
    };
    let slot: Rc<RefCell<Option<Entity<Shell>>>> = Rc::default();
    let s = slot.clone();
    let (_root, vcx) = cx.add_window_view(move |window, cx| {
        let view = shell::build(config, window, cx);
        *s.borrow_mut() = Some(view.clone());
        gpui_component::Root::new(view, window, cx)
    });
    // Tall enough for the chart and eight register rows: a shorter window folds it (#50).
    vcx.simulate_resize(gpui::size(gpui::px(1600.0), gpui::px(1600.0)));
    vcx.run_until_parked();
    let shell = slot.borrow().clone().unwrap();
    shell.update(vcx, |s, cx| s.connect_synthetic_agent(cx));
    vcx.run_until_parked();
    let events = |kind: &str| -> Vec<serde_json::Value> {
        std::fs::read_to_string(&report)
            .unwrap_or_default()
            .lines()
            .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
            .filter(|e| e["event"] == kind)
            .map(|e| e["data"].clone())
            .collect()
    };
    assert!(
        events("chart_loaded")
            .iter()
            .any(|e| e["chart"] == "balance")
    );

    // The pointer: click a day; the register shows that day.
    let b = vcx
        .debug_bounds("chart-balance-days")
        .expect("the account page draws the Balance chart");
    let at = b.origin + gpui::point(gpui::px(12.), b.size.height / 2.);
    vcx.simulate_mouse_move(at, None, Modifiers::none());
    vcx.run_until_parked();
    vcx.simulate_click(at, Modifiers::none());
    vcx.run_until_parked();
    let opened = events("chart_opened");
    let filtered = events("register_filtered");
    assert_eq!(
        filtered.last().unwrap()["day"],
        opened.last().unwrap()["opened"]
    );
    assert_eq!(
        opened.last().unwrap()["opened"],
        balance().points[0].date.as_str()
    );

    // The keyboard: the focused chart day is what `a` asks about (L5).
    vcx.simulate_keystrokes("right a");
    vcx.run_until_parked();
    let question = vcx.update(|_, cx| shell.read(cx).question(cx));
    let card = Chart::Balance(balance()).card(1).unwrap();
    assert_eq!(
        question,
        Some((Mode::Question, format!("Balance: {}", card.spoken())))
    );
    // On the page, `]` and Enter pin a scheduled day's card, and Esc lets it go (#36).
    let chart = vcx
        .update(|_, cx| {
            shell
                .read(cx)
                .page_view()
                .downcast::<purser_desktop::pages::account::AccountPage>()
                .ok()
                .and_then(|p| p.read(cx).chart().cloned())
        })
        .expect("the account page has its chart");
    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
    let focus = vcx.update(|_, cx| chart.read(cx).focus_handle(cx));
    vcx.update(|window, cx| window.focus(&focus, cx));
    vcx.simulate_keystrokes("] enter");
    vcx.run_until_parked();
    assert!(vcx.update(|_, cx| chart.read(cx).is_pinned()));
    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
    assert!(!vcx.update(|_, cx| chart.read(cx).is_pinned()));
    // "Show all days" clears the filter.
    let show_all = vcx
        .debug_bounds("register-show-all")
        .expect("the filter shows");
    vcx.simulate_click(show_all.center(), Modifiers::none());
    vcx.run_until_parked();
    assert!(events("register_filtered").last().unwrap()["day"].is_null());
    let _ = std::fs::remove_file(&report);
}

#[test]
fn a_focused_day_or_bar_is_the_servers_anchor() {
    use purser_desktop::agent::api::ApiAnchor;
    use purser_desktop::charts::view::chart_anchor;
    let charts = all_synthetic();
    // A history day of the Balance chart: that day of the account's balance history.
    let (_, balance) = &charts[0];
    let Chart::Balance(b) = balance else { panic!() };
    let day = b.points[0].date.as_str().to_string();
    let a = chart_anchor(balance, 0, "Balance: a day").unwrap();
    assert_eq!(a.kind(), "chart");
    let json = serde_json::to_value(&a).unwrap();
    assert_eq!(json["chart"], "balance_history");
    assert_eq!(json["account_id"], b.account_id.as_str());
    assert_eq!(json["range"], serde_json::json!({"start": day, "end": day}));
    assert_eq!(json["label"], "Balance: a day");
    // A forecast day is the forecast chart's.
    let f = b.points.iter().position(|p| p.forecast).unwrap();
    let json = serde_json::to_value(chart_anchor(balance, f, "x").unwrap()).unwrap();
    assert_eq!(json["chart"], "forecast");
    // A spending bar is its category over the chart's dates.
    let (_, spending) = &charts[3];
    let Chart::Spending(s) = spending else {
        panic!()
    };
    let json = serde_json::to_value(chart_anchor(spending, 0, "x").unwrap()).unwrap();
    assert_eq!(json["chart"], "spending");
    assert_eq!(json["category"], s.bars[0].key.as_str());
    // A month's budget bar is that budget line.
    let budget = charts
        .iter()
        .find_map(|(_, c)| matches!(c, Chart::Budget(_)).then_some(c))
        .unwrap();
    match chart_anchor(budget, 0, "x").unwrap() {
        ApiAnchor::BudgetLine { period, .. } => assert_eq!(period, "2026-12"),
        other => panic!("{other:?}"),
    }
}

// ---- the balance projection's scheduled days (#36, purser decision 379) -------------------------

/// The synthetic read's scheduled days, by date.
fn scheduled_index(b: &purser_desktop::charts::read::BalanceChart, date: &str) -> usize {
    b.points
        .iter()
        .position(|p| p.date.as_str() == date && p.events.as_ref().is_some_and(|e| !e.is_empty()))
        .unwrap()
}

#[test]
fn a_scheduled_days_card_names_each_payee_with_its_description_and_amount() {
    let b = balance();
    let chart = Chart::Balance(b.clone());
    // Two schedules from one payee on one day: the description under each tells them apart.
    let card = chart.card(scheduled_index(&b, "2027-01-03")).unwrap();
    let events: Vec<_> = card.rows.iter().filter(|r| r.swatch.is_none()).collect();
    assert_eq!(events[0].label, "Example Landlord");
    assert_eq!(events[0].detail.as_deref(), Some("Rent"));
    assert_eq!(events[0].value, "-$1,500.00");
    assert_eq!(events[1].label, "Example Landlord");
    assert_eq!(events[1].detail.as_deref(), Some("Parking"));
    // A screen reader hears the same card, in the same order.
    let spoken = card.spoken();
    assert!(
        spoken.contains(
            "Example Landlord, Rent minus $1,500.00, Example Landlord, Parking minus $150.00"
        ),
        "{spoken}"
    );
    // A transfer has no payee: its description names it, with nothing under it.
    let card = chart.card(scheduled_index(&b, "2026-12-18")).unwrap();
    let transfer = card
        .rows
        .iter()
        .find(|r| r.label == "Fabrikam Card payment")
        .unwrap();
    assert_eq!(transfer.detail, None);
    // A description that is the payee's name is not said twice.
    let card = chart.card(scheduled_index(&b, "2026-12-13")).unwrap();
    let coffee = card
        .rows
        .iter()
        .find(|r| r.label == "Contoso Coffee")
        .unwrap();
    assert_eq!(coffee.detail, None);
    // The read's ids came through for opening an occurrence.
    let day = &b.points[scheduled_index(&b, "2027-01-03")];
    let rent = &day.events.as_ref().unwrap()[0];
    assert!(rent.transaction_id.is_some() && rent.schedule_id.is_some());
    assert_eq!(
        rent.occurrence_date.as_ref().map(|d| d.as_str()),
        Some("2027-01-03")
    );
}

#[test]
fn an_event_from_a_server_before_decision_379_is_named_by_its_description() {
    let body = source::SYNTHETIC_BALANCE
        .replace("\"payee\": \"Example Landlord\",", "")
        .replace("\"payee\": \"Lucerne Utilities\",", "");
    let b: purser_desktop::charts::read::BalanceChart = serde_json::from_str(&body).unwrap();
    let card = Chart::Balance(b.clone())
        .card(scheduled_index(&b, "2027-01-03"))
        .unwrap();
    assert!(
        card.rows
            .iter()
            .any(|r| r.label == "Rent" && r.detail.is_none())
    );
}

#[test]
fn only_a_forecast_marks_scheduled_days_and_only_a_day_with_a_card_pins() {
    let b = balance();
    let chart = Chart::Balance(b.clone());
    assert!(chart.marks_scheduled());
    let days = chart.scheduled_days();
    let markers: Vec<usize> = b
        .markers
        .iter()
        .filter(|m| m.kind == purser_desktop::charts::read::MarkerKind::Scheduled)
        .filter_map(|m| m.index)
        .collect();
    assert_eq!(days, markers);
    // A scheduled day and the lowest point pin; a forecast day without events and a history
    // day do not.
    assert!(days.iter().all(|&i| chart.pins(i)));
    let lowest = b.extreme().unwrap().index.unwrap();
    assert!(chart.pins(lowest));
    let plain = (0..b.points.len())
        .find(|&i| b.points[i].forecast && !days.contains(&i) && i != lowest)
        .unwrap();
    assert!(!chart.pins(plain));
    assert!(!chart.pins(0));
    // Without a forecast, the chart marks nothing and nothing pins (as on the web).
    let mut history = b.clone();
    history.forecast = None;
    let history = Chart::Balance(history);
    assert!(!history.marks_scheduled());
    assert!(history.scheduled_days().is_empty());
    assert!(!history.pins(lowest));
    assert!(!history.summary().contains("Press ["));
    // Net worth keeps its behaviour.
    let nw = Request::NetWorth { range: None }.synthetic();
    assert!(!nw.marks_scheduled() && !nw.pins(0));
}

#[test]
fn brackets_step_between_scheduled_days_and_stay_at_the_ends() {
    let days = [3, 7, 12];
    assert_eq!(scheduled_step(&days, None, true), Some(3));
    assert_eq!(scheduled_step(&days, None, false), Some(12));
    assert_eq!(scheduled_step(&days, Some(5), true), Some(7));
    assert_eq!(scheduled_step(&days, Some(5), false), Some(3));
    assert_eq!(scheduled_step(&days, Some(7), true), Some(12));
    assert_eq!(scheduled_step(&days, Some(12), true), Some(12));
    assert_eq!(scheduled_step(&days, Some(3), false), Some(3));
    assert_eq!(scheduled_step(&days, Some(1), false), Some(3));
    assert_eq!(scheduled_step(&[], Some(1), true), None);
}

fn balance_request() -> Request {
    Request::Balance {
        account_id: "syn-checking".into(),
        query: BalanceQuery::default_for("checking", false),
    }
}

impl Harness<'_> {
    fn pinned(&mut self) -> bool {
        let c = self.chart.clone();
        self.cx.update(|_, cx| c.read(cx).is_pinned())
    }

    fn at(&mut self, item: usize) -> gpui::Point<gpui::Pixels> {
        let c = self.chart.clone();
        self.cx
            .update(|_, cx| c.read(cx).item_position(item))
            .expect("the plot was drawn")
    }

    fn hover(&mut self, at: gpui::Point<gpui::Pixels>) -> Option<usize> {
        self.cx.simulate_mouse_move(at, None, Modifiers::none());
        self.cx.run_until_parked();
        self.events("chart_hover")
            .last()
            .and_then(|e| e["item"].as_u64())
            .map(|i| i as usize)
    }
}

#[gpui::test]
fn brackets_jump_between_scheduled_days_and_say_their_card(cx: &mut TestAppContext) {
    let mut h = open_chart(cx, balance_request());
    let b = balance();
    let chart = Chart::Balance(b.clone());
    let days = chart.scheduled_days();
    // From today (the forecast's day 0, itself a scheduled day), ] goes to the next one.
    let today = h.item().unwrap();
    assert_eq!(today, days[0]);
    h.keys("]");
    assert_eq!(h.item(), Some(days[1]));
    h.keys("] ]");
    assert_eq!(h.item(), Some(days[3]));
    h.keys("[");
    assert_eq!(h.item(), Some(days[2]));
    // A screen reader hears the day's card: its payees and amounts.
    let step = h.events("chart_step").last().cloned().unwrap();
    assert_eq!(step["label"], chart.card(days[2]).unwrap().spoken());
    assert!(
        step["label"]
            .as_str()
            .unwrap()
            .contains("Fabrikam Card payment minus $1,902.09")
    );
    // At the last one, ] stays.
    h.keys("end ]");
    assert_eq!(h.item(), Some(*days.last().unwrap()));
    // An arrow from a scheduled day still steps one day.
    h.keys("[ left");
    assert_eq!(h.item(), Some(days[days.len() - 2] - 1));
}

#[gpui::test]
fn enter_pins_a_day_with_a_card_and_esc_lets_it_go(cx: &mut TestAppContext) {
    let mut h = open_chart(cx, balance_request());
    let b = balance();
    let days = Chart::Balance(b.clone()).scheduled_days();
    h.keys("] enter");
    assert!(h.pinned(), "Enter on a scheduled day pins its card");
    assert_eq!(
        h.opened.borrow().last(),
        Some(&Opened::Day(b.points[days[1]].date.clone())),
        "and still opens the day for the register"
    );
    let pin = h.events("chart_pinned").last().cloned().unwrap();
    assert_eq!(pin["pinned"], true);
    assert_eq!(pin["item"], days[1]);
    // Esc is bound in the shell's key context, which this harness has not: send its action.
    h.cx.dispatch_action(commands::Dismiss);
    h.cx.run_until_parked();
    assert!(!h.pinned());
    assert_eq!(h.events("chart_pinned").last().unwrap()["pinned"], false);
    // A day without a card opens but does not pin.
    h.keys("right enter");
    assert!(!h.pinned());
    assert_eq!(h.opened.borrow().len(), 2);
    // A range switch lets go of a pin.
    h.keys("] enter");
    assert!(h.pinned());
    let five = h.cx.debug_bounds("chart-balance-history-6m").unwrap();
    h.cx.simulate_click(five.center(), Modifiers::none());
    h.cx.run_until_parked();
    assert!(!h.pinned());
}

#[gpui::test]
fn the_pointer_snaps_to_a_scheduled_day_within_twelve_pixels(cx: &mut TestAppContext) {
    let mut h = open_chart(cx, balance_request());
    let b = balance();
    let target = scheduled_index(&b, "2026-12-16");
    let x = h.at(target);
    let spacing = (x.x - h.at(target - 1).x).as_f32();
    assert!(spacing > 0. && spacing < 24., "a day is {spacing} px wide");
    // Past half a day towards the day before (which is nearer), within 12 px: the scheduled day.
    let off = (spacing / 2. + 12.) / 2.;
    assert!(off > spacing / 2. && off <= 12.);
    let near = x - gpui::point(gpui::px(off), gpui::px(0.));
    assert_eq!(h.hover(near), Some(target));
    assert_eq!(h.events("chart_hover").last().unwrap()["scheduled"], true);
    // 13 px away it reads the nearest day.
    let far = x - gpui::point(gpui::px(13.), gpui::px(0.));
    let nearest = h.hover(far).unwrap();
    assert_ne!(nearest, target);
    assert!(nearest < target);
    // The row under the axis snaps the same way: the pointer below the line, at the day's x.
    let row = gpui::point(
        near.x,
        h.cx.debug_bounds("chart-balance-days").unwrap().bottom() - gpui::px(10.),
    );
    assert_eq!(h.hover(row), Some(target));
}

#[gpui::test]
fn a_click_pins_until_a_click_elsewhere(cx: &mut TestAppContext) {
    let mut h = open_chart(cx, balance_request());
    let b = balance();
    let rent = scheduled_index(&b, "2027-01-03");
    let at = h.at(rent);
    h.hover(at);
    h.cx.simulate_click(at, Modifiers::none());
    h.cx.run_until_parked();
    assert!(h.pinned());
    assert_eq!(h.item(), Some(rent));
    // Moving the pointer moves nothing while the card is pinned.
    let other = h.at(rent - 20);
    h.cx.simulate_mouse_move(other, None, Modifiers::none());
    h.cx.run_until_parked();
    assert!(h.pinned());
    assert_eq!(h.item(), Some(rent));
    // A click on another day with a card moves the pin there.
    let pay = scheduled_index(&b, "2026-12-21");
    let at = h.at(pay);
    h.cx.simulate_click(at, Modifiers::none());
    h.cx.run_until_parked();
    assert!(h.pinned());
    assert_eq!(h.item(), Some(pay));
    // A click on a day without a card opens that day and lets go.
    let plain = h.at(pay + 2);
    h.cx.simulate_click(plain, Modifiers::none());
    h.cx.run_until_parked();
    assert!(!h.pinned());
    assert_eq!(h.item(), Some(pay + 2));
    assert_eq!(
        h.opened.borrow().last(),
        Some(&Opened::Day(b.points[pay + 2].date.clone()))
    );
    // Pinned again, a press outside the chart lets go.
    let at = h.at(pay);
    h.hover(at);
    h.cx.simulate_click(at, Modifiers::none());
    h.cx.run_until_parked();
    assert!(h.pinned());
    h.cx.simulate_click(gpui::point(gpui::px(2.), gpui::px(2.)), Modifiers::none());
    h.cx.run_until_parked();
    assert!(!h.pinned());
}

#[gpui::test]
fn a_chart_without_scheduled_days_never_pins(cx: &mut TestAppContext) {
    let mut h = open_chart(cx, Request::NetWorth { range: None });
    h.keys("enter");
    assert!(!h.pinned());
    let before = h.item();
    h.keys("]");
    assert_eq!(
        h.item(),
        before,
        "[ and ] do nothing on a chart with no scheduled days"
    );
    assert!(h.events("chart_pinned").is_empty());
}

// ---- the Balance legend (purser#1490, decision 416; L57) -------------------------------------------

#[test]
fn the_balance_card_keys_its_lines_in_a_legend() {
    let (_, chart) = all_synthetic().remove(0);
    let keys: Vec<(String, String)> = chart
        .legend()
        .into_iter()
        .map(|k| (k.label, k.hint))
        .collect();
    assert_eq!(
        keys,
        [
            (
                "Balance".into(),
                "The balance at the end of each day.".into()
            ),
            (
                "Forecast · 7 scheduled".into(),
                "What your 7 scheduled transactions do to the balance.".into()
            ),
            (
                "Estimate range".into(),
                "Bills with estimated amounts could land anywhere in the band.".into()
            ),
        ]
    );
    // The sentences under the plot are the alerts alone: no footnote sentence, and the open
    // schedule suggestions (every account's) are not this card's.
    let Chart::Balance(b) = &chart else { panic!() };
    assert_eq!(chart.notes().len(), b.alerts.len());
    assert!(chart.notes().iter().all(|n| !n.contains("suggested")));
    assert!(chart.could_dip().is_none());
    // A day's card ends with what selecting it does; its spoken name does not repeat it.
    let card = chart.card(0).unwrap();
    assert_eq!(
        card.foot.as_deref(),
        Some("Click to see it in the register")
    );
    assert!(!card.spoken().contains("Click to see"));
    assert!(
        chart
            .summary()
            .contains("Select a day to see it in the register.")
    );
}

#[test]
fn a_cards_legend_says_amount_owed_and_one_scheduled() {
    let (_, chart) = all_synthetic().remove(1);
    let keys = chart.legend();
    assert_eq!(keys[0].label, "Amount owed");
    assert_eq!(keys[0].hint, "What is owed at the end of each day.");
    assert_eq!(keys[1].label, "Forecast · 1 scheduled");
    assert_eq!(
        keys[1].hint,
        "What your 1 scheduled transaction does to the amount owed."
    );
    assert_eq!(keys.len(), 2, "no band, no match waiting");
}

#[test]
fn a_flat_forecast_a_waiting_match_and_a_dip_say_so() {
    let (_, mut chart) = all_synthetic().remove(0);
    let Chart::Balance(b) = &mut chart else {
        panic!()
    };
    let f = b.footnote.as_mut().unwrap();
    f.flat = true;
    f.banded = false;
    f.matches_pending = 2;
    f.could_dip = b
        .points
        .last()
        .map(|p| purser_desktop::charts::read::DateValue {
            date: p.date.clone(),
            value: p.value.clone(),
        });
    let keys: Vec<String> = chart.legend().into_iter().map(|k| k.label).collect();
    assert_eq!(
        keys,
        ["Balance", "No scheduled transactions",],
        "a waiting match is on its row and in Needs attention, not here (L117)"
    );
    let (line, hint) = chart.could_dip().unwrap();
    assert!(line.starts_with("Could dip to $"), "{line}");
    assert_eq!(
        hint,
        "If estimated amounts come in at the edge of their range."
    );
}

// ---------------------------------------------------------------------------------------------
// The design-language round (#81): value axis, legends, the brokerage line, empty charts, the
// investment charts' keys, the shorter chart.
// ---------------------------------------------------------------------------------------------

fn decimal(m: &Money) -> rust_decimal::Decimal {
    m.decimal()
}

#[test]
fn the_value_axis_labels_the_reads_high_and_low_and_one_round_step() {
    use purser_desktop::charts::axis::Edge;
    use purser_desktop::charts::draw::{line_axis, line_values};
    for (name, chart) in all_synthetic() {
        let values = line_values(&chart);
        if values.is_empty() {
            continue; // the bar charts have no value axis
        }
        let json: serde_json::Value = serde_json::from_str(raw(name)).unwrap();
        let mut sent = BTreeSet::new();
        allowed(&json, &mut sent);
        let hi = values.iter().map(|m| decimal(m)).max().unwrap();
        let lo = values.iter().map(|m| decimal(m)).min().unwrap();
        let high = values.iter().find(|m| decimal(m) == hi).unwrap();
        let low = values.iter().find(|m| decimal(m) == lo).unwrap();
        // The high and low the axis labels are values the read sent.
        assert!(
            sent.contains(&high.display()) && sent.contains(&low.display()),
            "{name}"
        );
        let lines = line_axis(&chart, lo, hi, 120.);
        assert_eq!(lines[0].edge, Edge::High);
        assert_eq!(lines[0].label, words::compact(hi, "USD"), "{name}");
        assert_eq!(lines[1].edge, Edge::Low);
        assert_eq!(lines[1].label, words::compact(lo, "USD"), "{name}");
        assert!(lines.len() <= 3, "{name}: two or three labels");
        if let Some(step) = lines.get(2) {
            assert_eq!(step.edge, Edge::Step);
            assert!(step.value > lo && step.value < hi, "{name}");
            // A round value: at most two significant digits.
            let digits = step.value.abs().normalize().mantissa().to_string();
            assert!(
                digits.trim_end_matches('0').len() <= 2,
                "{name}: {}",
                step.value
            );
        }
    }
}

#[test]
fn a_brokerage_balance_draws_what_was_put_in_and_labels_the_gain() {
    let (_, chart) = all_synthetic().pop().unwrap();
    let Chart::Balance(b) = &chart else { panic!() };
    assert!(b.has_put_in());
    let keys: Vec<(String, String)> = chart
        .legend()
        .into_iter()
        .map(|k| (k.label, k.hint))
        .collect();
    assert_eq!(
        keys,
        [
            ("Value".into(), String::new()),
            (
                "Starting value plus money added".into(),
                "The value with the market taken out: the gap above it is your gain.".into()
            ),
        ]
    );
    let last = b.points.len() - 1;
    let card = chart.card(last).unwrap();
    let rows: Vec<(&str, &str)> = card
        .rows
        .iter()
        .map(|r| (r.label.as_str(), r.value.as_str()))
        .collect();
    let p = &b.points[last];
    assert_eq!(
        rows,
        [
            ("Value", p.value.display().as_str()),
            (
                "Starting value plus money added",
                p.put_in.as_ref().unwrap().display().as_str()
            ),
            ("Gain", words::signed(p.gain.as_ref().unwrap()).as_str()),
        ]
    );
    let gain = b.tiles.gain.as_ref().unwrap();
    assert_eq!(
        chart.gain_label().map(|g| g.0),
        Some(format!("{} gain", words::whole_signed(gain, "USD")))
    );
    // With a forecast after the history the gain is not labelled, as on the web.
    let mut ahead = b.clone();
    ahead.points[last].forecast = true;
    assert!(Chart::Balance(ahead).gain_label().is_none());
    // An ordinary account draws no such line.
    let (_, checking) = all_synthetic().remove(0);
    assert!(checking.legend().iter().all(|k| k.id != "put-in"));
    assert!(checking.gain_label().is_none());
}

#[test]
fn the_budget_chart_says_each_bar_and_keys_every_mark() {
    let (_, chart) = all_synthetic().remove(4);
    let Chart::Budget(b) = &chart else { panic!() };
    let labels: Vec<String> = chart.legend().into_iter().map(|k| k.label).collect();
    assert_eq!(
        labels,
        [
            "Budget",
            "Actual",
            "Scheduled to come",
            "Where spending would be at an even pace",
            "Over budget",
            "Projected over: scheduled bills would take it past the budget",
            "Where the budget ends, on a bar that runs past it",
        ]
    );
    let bars: Vec<_> = b.groups.iter().flat_map(|g| &g.bars).collect();
    assert_eq!(model::budget_amounts(bars[0]), "$612 of $900");
    let transport = bars.iter().find(|x| x.name == "Transport").unwrap();
    assert_eq!(model::budget_amounts(transport), "$301 of $250");
    assert_eq!(model::budget_over(transport), (true, false));
    // Income is never "over".
    let salary = bars.iter().find(|x| x.kind == "income").unwrap();
    assert_eq!(model::budget_over(salary), (false, false));
    // One scale: the over-budget bar runs past its track; the others stay within theirs.
    let shapes = model::budget_shapes(b);
    let at = bars.iter().position(|x| x.name == "Transport").unwrap();
    assert!(shapes[at].beyond());
    assert!(shapes.iter().all(|s| s.actual <= 1.0 && s.track <= 1.0));
    // Its group headings are the read's.
    let headings: Vec<&str> = b.groups.iter().map(|g| g.label.as_str()).collect();
    assert_eq!(headings, ["Spending", "Income"]);
    // A budget with no pace, nothing scheduled and nothing over keys only what it draws.
    let mut quiet = b.clone();
    quiet.legend.paced = false;
    quiet.legend.scheduled = false;
    quiet.counts.projected_over = 0;
    for g in &mut quiet.groups {
        for bar in &mut g.bars {
            bar.actual = bar.budget.clone();
            bar.scheduled_remaining = None;
            bar.expected_to_date = None;
        }
    }
    let labels: Vec<String> = Chart::Budget(quiet)
        .legend()
        .into_iter()
        .map(|k| k.label)
        .collect();
    assert_eq!(labels, ["Budget", "Actual", "Over budget"]);
}

#[test]
fn a_chart_with_nothing_to_draw_says_why() {
    let mut charts = all_synthetic();
    for (name, chart) in charts.iter_mut() {
        assert_eq!(chart.empty(), None, "{name} has something to draw");
        match chart {
            Chart::Balance(b) => b.points.truncate(1),
            Chart::NetWorth(n) => n.points.truncate(1),
            Chart::Spending(s) => {
                s.bars.clear();
                s.everything_else = None;
            }
            Chart::Budget(b) => b.groups.iter_mut().for_each(|g| g.bars.clear()),
        }
    }
    let said: Vec<_> = charts.iter().map(|(_, c)| c.empty().unwrap()).collect();
    assert_eq!(
        said,
        [
            "No balance history yet.",
            "No balance history yet.",
            "Not enough history yet to draw a trend.",
            "No spending in this period.",
            "No lines for this period yet.",
            "No balance history yet.",
        ]
    );
    let Chart::NetWorth(mut n) = charts.remove(2).1 else {
        panic!()
    };
    n.history_start = None;
    assert_eq!(
        Chart::NetWorth(n).empty(),
        Some("No transactions yet: net worth history starts with the first one.")
    );
}

#[gpui::test]
fn the_account_pages_shorter_chart_is_170_pixels_of_plot(cx: &mut TestAppContext) {
    let h = open_chart(cx, balance_request());
    let tall = h.cx.debug_bounds("chart-balance-days").unwrap().size.height;
    let chart = h.chart.clone();
    h.cx.update(|_, cx| chart.update(cx, |c, cx| c.set_compact(true, cx)));
    h.cx.run_until_parked();
    let short = h.cx.debug_bounds("chart-balance-days").unwrap().size.height;
    // 170 px of plot and the 18 px row of scheduled days.
    assert_eq!(short, gpui::px(188.));
    assert!(short <= tall + gpui::px(1.), "{short:?} {tall:?}");
}

fn investment_series(days: usize) -> serde_json::Value {
    let series: Vec<_> = (0..days)
        .map(|i| {
            serde_json::json!({
                "date": format!("2026-11-{:02}", i + 1),
                "value": format!("{}.00", 1000 + i * 10),
                "put_in": "1000.00",
                "growth": format!("0.{:04}", i * 7),
            })
        })
        .collect();
    serde_json::json!({ "series": series })
}

#[gpui::test]
fn investment_charts_step_by_day_on_the_keys_and_the_pointer(cx: &mut TestAppContext) {
    use purser_desktop::charts::investments::InvestmentPlot;
    let report = std::env::temp_dir().join(format!(
        "purser-investment-test-{}-{:?}.jsonl",
        std::process::id(),
        std::time::SystemTime::now()
    ));
    let r = report.clone();
    cx.update(|cx| {
        gpui_component::init(cx);
        let bindings = commands::key_bindings(cx);
        cx.bind_keys(bindings);
        cx.set_global(report::Report::new(Some(r)));
        appearance::init(false, false, cx);
    });
    let slot: Rc<RefCell<Option<Entity<InvestmentPlot>>>> = Rc::default();
    let s = slot.clone();
    let (_root, vcx) = cx.add_window_view(move |window, cx| {
        let plot = InvestmentPlot::new(&investment_series(30), "USD".into(), false).unwrap();
        let plot = cx.new(|_| plot);
        *s.borrow_mut() = Some(plot.clone());
        gpui_component::Root::new(plot, window, cx)
    });
    vcx.run_until_parked();
    let plot = slot.borrow().clone().unwrap();
    let selected = |vcx: &mut VisualTestContext| vcx.update(|_, cx| plot.read(cx).selected());
    assert_eq!(selected(vcx), 29, "the chart opens on the last day");

    // The pointer: a click at the plot's left edge steps to the first day and takes the keys.
    let bounds = vcx.debug_bounds("investment-history-plot").unwrap();
    let at = bounds.origin + gpui::point(gpui::px(14.), bounds.size.height / 2.);
    vcx.simulate_mouse_move(at, None, Modifiers::none());
    vcx.run_until_parked();
    vcx.simulate_click(at, Modifiers::none());
    vcx.run_until_parked();
    assert_eq!(selected(vcx), 0);

    for (keys, want) in [
        ("right right", 2),
        ("left", 1),
        ("j j", 3),
        ("k", 2),
        ("pagedown", 9),
        ("pageup", 2),
        ("end", 29),
        ("home", 0),
    ] {
        vcx.simulate_keystrokes(keys);
        vcx.run_until_parked();
        assert_eq!(selected(vcx), want, "{keys}");
    }
    // Each step says the day's card, with each line drawn and its value that day.
    let steps: Vec<serde_json::Value> = std::fs::read_to_string(&report)
        .unwrap_or_default()
        .lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .filter(|e| e["event"] == "chart_step")
        .map(|e| e["data"].clone())
        .collect();
    assert_eq!(
        steps.last().unwrap()["label"],
        "Nov 1, 2026, Value $1,000.00, Starting value plus money added $1,000.00"
    );
    let _ = std::fs::remove_file(&report);
}
