//! In-process walkthroughs of the holdings table and the holding page (issue #81, L93–L95) on a
//! synthetic portfolio: Index Brokerage (EXTM, EXIN, entered in Purser) and Stock Plan (EXCO,
//! with seven lots and an award). Keyboard only, then pointer only; the agent's anchor is the
//! focused row, lot or holding.

use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext};
use gpui_component::Root;
use purser_desktop::commands;
use purser_desktop::config::{Config, StartPage};
use purser_desktop::nav::Route;
use purser_desktop::reads::{self, OnBody, ReadSource};
use purser_desktop::shell::{self, Shell};
use serde_json::{Value, json};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

fn line(
    symbol: &str,
    name: &str,
    qty: &str,
    value: &str,
    gain: &str,
    lots: i64,
    position: &str,
) -> Value {
    json!({
        "symbol": symbol, "name": name, "kind": "security", "quantity": qty, "price": "62.2400",
        "market_value": value, "cost_basis": "100.00", "unrealized_gain": gain, "gain_pct": "16.09",
        "weight_pct": "56.61", "manual_price": true, "stale_price": false, "no_price": false,
        "unpriceable": false, "value_out_of_range": false, "open_lots": lots,
        "position_id": position, "performance": null
    })
}

fn portfolio(account: Option<&str>) -> Value {
    let brokerage = json!({
        "account_id": "acct-brokerage", "name": "Index Brokerage", "currency": "USD",
        "investment_group": "brokerage", "investment_kind": "brokerage", "tax_treatment": "taxable",
        "source": "manual", "closed": false, "as_of": "2026-12-19",
        "market_value": "18269.20", "cash": "0.00", "cash_weight_pct": "0", "total": "18269.20",
        "unrealized_gain": "3269.20", "gain_pct": "21.79", "cost_basis": "15000.00",
        "lines": [
            line("EXTM", "Example Total Market Fund", "40.0000000000", "10342.00", "1942.00", 0, "pos-extm"),
            line("EXIN", "Example International Fund", "120.0000000000", "7927.20", "1327.20", 0, "pos-exin"),
        ],
        "unvested": []
    });
    let plan = json!({
        "account_id": "acct-plan", "name": "Stock Plan", "currency": "USD",
        "investment_group": "brokerage", "investment_kind": "stock_plan", "tax_treatment": "taxable",
        "source": "manual", "closed": false, "as_of": "2026-12-19",
        "market_value": "9149.28", "cash": "0.00", "cash_weight_pct": "0", "total": "9149.28",
        "unrealized_gain": "1268.40", "gain_pct": "16.09", "cost_basis": "7880.88",
        "lines": [line("EXCO", "Example Corp", "147.0000000000", "9149.28", "1268.40", 7, "pos-exco")],
        "unvested": []
    });
    let accounts = match account {
        Some("acct-plan") => vec![plan],
        Some(_) => vec![brokerage],
        None => vec![brokerage, plan],
    };
    json!({
        "as_of": "2026-12-24", "group_by": "account", "groups": ["brokerage"],
        "stale_price": 0, "no_price": 0, "unpriceable": 0, "benchmark": null,
        "totals": [{"currency": "USD", "market_value": "27418.48", "cash": "0.00", "total": "27418.48"}],
        "sections": [{"key": "brokerage", "currency": "USD", "total": "27418.48", "cash": "0.00",
                      "account_ids": accounts.iter().map(|a| a["account_id"].clone()).collect::<Vec<_>>(),
                      "holdings": []}],
        "accounts": accounts, "lines": []
    })
}

fn lots() -> Value {
    let lot = |i: usize, day: &str| {
        json!({
            "id": format!("lot-{i}"), "acquired_on": day, "acquisition": "rsu_vest",
            "plan": "Restricted stock units", "remaining": "21.0000000000",
            "opened_quantity": "21.0000000000", "current_basis_per_share": "46.66",
            "remaining_basis": "979.86", "market_value": "1307.04", "unrealized_gain": "327.18",
            "gain_pct": "33.39", "term": "long", "long_on": null,
            "total_return": {"value": null, "reason": "no_total_return"},
            "benchmark_return": {"value": null, "reason": "no_total_return"}
        })
    };
    json!({
        "position": {"symbol": "EXCO", "kind": "security", "quantity": "147.0000000000",
                     "market_value": "9149.28", "cost_basis": "7880.88", "unrealized_gain": "1268.40",
                     "gain_pct": "16.09", "price": "62.2400", "price_as_of": "2026-12-19"},
        "summary": {"open_lots": 2, "unallocated_quantity": "0", "over_count": "0", "capture": null},
        "lots": [lot(0, "2025-06-15"), lot(1, "2025-09-15")],
        "lots_total": {"quantity": "42", "market_value": "2614.08", "cost_basis": "1959.72", "unrealized_gain": "654.36"},
        "unallocated_value": null, "closed": [], "next_cursor": null, "benchmark": null
    })
}

#[derive(Default)]
struct Fixture(Cell<u64>);

impl ReadSource for Fixture {
    fn watch(&self, path: &str, on_body: OnBody, cx: &mut gpui::App) -> u64 {
        let (route, query) = path.split_once('?').unwrap_or((path, ""));
        let value = match route {
            "/clock" => json!({"ledger_today": "2026-12-24"}),
            "/holdings/portfolio" if query.contains("account=acct-plan") => {
                portfolio(Some("acct-plan"))
            }
            "/holdings/portfolio" => portfolio(None),
            "/accounts/acct-plan/holdings/summary" => json!({
                "lines": [{"symbol": "EXCO", "position_id": "pos-exco"}],
                "unvested": [{"symbol": "EXCO", "units": "150.0000000000", "value": "9336.00",
                              "price": "62.24", "next_vest_date": "2027-03-15",
                              "next_vest_units": "30.0000000000", "complete": true}]
            }),
            "/accounts/acct-plan/positions" => json!([{
                "id": "pos-exco", "symbol": "EXCO", "name": "Example Corp", "quantity": "147.0000000000",
                "closed_at": null, "tracks_lots": true, "kind": "security"
            }]),
            "/positions/pos-exco/lots" => lots(),
            "/accounts/acct-plan/awards" => json!({"awards": [], "unvested": []}),
            _ => json!({}),
        };
        cx.defer(move |cx| on_body(Ok(value), cx));
        self.0.set(self.0.get() + 1);
        self.0.get()
    }
    fn unwatch(&self, _: u64) {}
    fn refresh(&self, _: &str, _: &mut gpui::App) {}
    fn is_live(&self) -> bool {
        false
    }
}

struct App<'a> {
    shell: Entity<Shell>,
    cx: &'a mut VisualTestContext,
}

fn open(cx: &mut TestAppContext, route: Route) -> App<'_> {
    cx.update(|cx| {
        gpui_component::init(cx);
        let bindings = commands::key_bindings(cx);
        cx.bind_keys(bindings);
    });
    let slot: Rc<RefCell<Option<Entity<Shell>>>> = Rc::default();
    let config = Config {
        synthetic: true,
        memory_secrets: true,
        synthetic_rows: 20,
        watch_desktop: false,
        start: Some(StartPage::Route(Route::Overview)),
        ..Config::default()
    };
    let s = slot.clone();
    let (_root, vcx) = cx.add_window_view(move |window, cx| {
        let view = shell::build(config, window, cx);
        *s.borrow_mut() = Some(view.clone());
        Root::new(view, window, cx)
    });
    vcx.run_until_parked();
    let shell = slot.borrow().clone().expect("shell built");
    shell.update(vcx, |s, cx| s.connect_synthetic_agent(cx));
    vcx.run_until_parked();
    vcx.update(|_, cx| reads::set_source(Rc::new(Fixture::default()), cx));
    vcx.update(|w, cx| shell::navigate(route, w, cx));
    vcx.run_until_parked();
    App { shell, cx: vcx }
}

impl App<'_> {
    fn keys(&mut self, keys: &str) {
        self.cx.simulate_keystrokes(keys);
        self.cx.run_until_parked();
    }

    fn click(&mut self, selector: &'static str) {
        let b = self
            .cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("nothing drawn as {selector:?}"));
        self.cx.simulate_click(b.center(), Modifiers::none());
        self.cx.run_until_parked();
    }

    fn drawn(&mut self, selector: &'static str) -> bool {
        self.cx.debug_bounds(selector).is_some()
    }

    fn route(&mut self) -> Route {
        let shell = self.shell.clone();
        self.cx.update(|_, cx| shell.read(cx).route(cx))
    }

    /// What Ask would ask about: the focused row, in words.
    fn asked(&mut self) -> String {
        self.keys("a");
        let shell = self.shell.clone();
        let q = self
            .cx
            .update(|_, cx| shell.read(cx).question(cx).map(|(_, label)| label));
        self.keys("escape");
        q.expect("Ask opened")
    }
}

/// I6, I11: the holdings are one table; j and k move, Ask asks about the focused holding, and
/// Enter opens its page.
#[gpui::test]
fn the_holdings_table_is_walked_by_keys(cx: &mut TestAppContext) {
    let mut app = open(cx, Route::Investments);
    assert_eq!(app.route(), Route::Investments);
    // Index Brokerage's heading, EXTM, EXIN, its cash; Stock Plan's heading, EXCO, its cash.
    for row in [
        "holdings-row-0",
        "holdings-row-1",
        "holdings-row-2",
        "holdings-row-3",
        "holdings-row-4",
        "holdings-row-5",
        "holdings-row-6",
    ] {
        assert!(app.drawn(row), "{row}");
    }
    app.click("holdings-row-1");
    assert_eq!(app.asked(), "Holding · EXTM in Index Brokerage");
    app.keys("j");
    assert_eq!(app.asked(), "Holding · EXIN in Index Brokerage");
    app.keys("k k");
    assert_eq!(app.asked(), "Account · Index Brokerage");
    // ← on the account heading folds it: its holdings leave the table.
    app.keys("left");
    assert!(!app.drawn("holdings-row-6"), "Index Brokerage folded");
    app.keys("right");
    assert!(app.drawn("holdings-row-6"));
    app.keys("j enter");
    assert_eq!(
        app.route(),
        Route::Holding {
            account_id: "acct-brokerage".into(),
            symbol: "EXTM".into()
        }
    );
}

/// I6: a holding with lots opens to them under it (→), in the same columns.
#[gpui::test]
fn a_holding_opens_to_its_lots(cx: &mut TestAppContext) {
    let mut app = open(cx, Route::Investments);
    app.click("holdings-row-5");
    assert_eq!(app.asked(), "Holding · EXCO in Stock Plan");
    assert!(!app.drawn("holdings-row-8"));
    app.keys("right");
    // EXCO's two lots under it, then the cash.
    assert!(app.drawn("holdings-row-8"), "two lots under EXCO");
    app.keys("j");
    assert_eq!(app.asked(), "Lot · EXCO · Jun 15, 2025");
}

/// I1, I11: the holding page is one page: its lots are a table; Ask about the focused lot sends
/// that lot, and with nothing in a table focused, the holding.
#[gpui::test]
fn the_holding_page_asks_about_the_focused_lot(cx: &mut TestAppContext) {
    let mut app = open(
        cx,
        Route::Holding {
            account_id: "acct-plan".into(),
            symbol: "EXCO".into(),
        },
    );
    assert!(app.drawn("page-header"));
    assert!(app.drawn("lots-row-0") && app.drawn("lots-row-1"));
    app.click("lots-row-1");
    assert_eq!(app.asked(), "Lot · EXCO · Sep 15, 2025");
    app.keys("k");
    assert_eq!(app.asked(), "Lot · EXCO · Jun 15, 2025");
    // Show closed lots is a toggle chip by the table.
    assert!(app.drawn("lots-show-closed"));
}
