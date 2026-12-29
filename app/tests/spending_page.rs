//! In-process walkthroughs of Spending (issue #81) on the synthetic spending chart and a
//! deterministic summary read: Where it went as the kit's table, keyboard only, then pointer
//! only. The chart's synthetic answer is December 1 to 13, 2026 against November 1 to 13:
//! Housing 55% (the same as November), Food 20% ($46.30 more), Transport, Utilities, Shopping.

use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext};
use gpui_component::Root;
use purser_desktop::commands;
use purser_desktop::config::{Config, StartPage};
use purser_desktop::nav::Route;
use purser_desktop::reads::{self, OnBody, ReadSource};
use purser_desktop::shell::{self, Shell};
use serde_json::json;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

#[derive(Default)]
struct Fixture(Cell<u64>);

impl ReadSource for Fixture {
    fn watch(&self, path: &str, on_body: OnBody, cx: &mut gpui::App) -> u64 {
        let (route, query) = path.split_once('?').unwrap_or((path, ""));
        let value = match route {
            "/clock" => json!({"ledger_today": "2026-12-13"}),
            "/accounts" => json!([
                {"id": "chk", "name": "Checking", "type": "checking", "closed_at": null},
                {"id": "card", "name": "Example Card", "type": "credit_card", "closed_at": null},
                {"id": "mort", "name": "Mortgage", "type": "loan", "closed_at": null},
                {"id": "eq", "name": "Opening balances", "type": "equity", "is_virtual": true}
            ]),
            "/spending/summary" if query.contains("group_by=payee") => json!({
                "grand_total": "200.00", "group_count": 2, "truncated": false,
                "groups": [
                    {"key": "Corner Grocer", "name": "Corner Grocer", "total": "150.00",
                     "share_pct": 75, "previous": "170.00", "change": "-20.00"},
                    {"key": "(none)", "name": "(none)", "total": "50.00",
                     "share_pct": 25, "previous": "0", "change": "50.00"}
                ]
            }),
            "/spending/summary" if query.contains("category=expenses.food") => json!({
                "grand_total": "612.48", "group_count": 2, "truncated": false,
                "groups": [
                    {"key": "expenses.food", "name": "Food", "total": "112.48",
                     "has_children": false},
                    {"key": "expenses.food.coffee", "name": "Coffee", "total": "500.00",
                     "has_children": false}
                ]
            }),
            "/spending/summary" => json!({
                "grand_total": "3007.68", "group_count": 5, "truncated": false,
                "groups": [{"key": "expenses.housing", "name": "Housing", "total": "1650.00"}]
            }),
            _ => json!([]),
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

fn open(cx: &mut TestAppContext) -> App<'_> {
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
        start: Some(StartPage::Route(Route::Spending)),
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
        let q = self.cx.update(|_, cx| {
            shell.read(cx).question(cx).map(|(m, label)| {
                (
                    !matches!(m, purser_desktop::agent::api::Mode::Change),
                    label,
                )
            })
        });
        self.keys("escape");
        let focused = self
            .cx
            .update(|w, cx| shell.read(cx).page_focus(cx).contains_focused(w, cx));
        let (ask, label) = q.unwrap_or_else(|| panic!("Ask opened (page focused: {focused})"));
        assert!(ask);
        label
    }
}

#[gpui::test]
fn a_start_page_is_the_sidebars_current_page(cx: &mut TestAppContext) {
    let app = open(cx);
    let shell = app.shell.clone();
    let current = app
        .cx
        .update(|_, cx| shell.read(cx).sidebar().read(cx).current().clone());
    assert_eq!(current, Route::Spending);
}

#[gpui::test]
fn keyboard_only_walkthrough(cx: &mut TestAppContext) {
    let mut app = open(cx);
    // The table takes the focus with a click on its first row; then only keys.
    app.click("where-table-row-0");
    assert_eq!(
        app.asked(),
        "Spending: Housing, 55%, the same as November, $1,650.00"
    );
    app.keys("j");
    assert_eq!(
        app.asked(),
        "Spending: Food, 20%, $46.30 more than November, $612.48"
    );
    // → opens Food under its own row; → again steps into it; ← goes back to the parent; ←
    // closes it.
    assert!(!app.drawn("where-table-row-6"), "five rows and the total");
    app.keys("right");
    assert!(app.drawn("where-table-row-7"), "Food's two rows under it");
    app.keys("right");
    assert_eq!(
        app.asked(),
        "Spending: Food (not in a sub-category), $112.48"
    );
    app.keys("j");
    assert_eq!(app.asked(), "Spending: Coffee, $500.00");
    // Enter opens the row's transactions, over the period.
    app.keys("enter");
    let Route::Transactions { query } = app.route() else {
        panic!("Enter opens Transactions");
    };
    assert!(query.contains("category=expenses.food.coffee"), "{query}");
    assert!(query.contains("start=2026-12-01"), "{query}");
}

#[gpui::test]
fn left_closes_and_brackets_step_the_period(cx: &mut TestAppContext) {
    let mut app = open(cx);
    app.click("where-table-row-1");
    app.keys("right right left");
    assert_eq!(
        app.asked(),
        "Spending: Food, 20%, $46.30 more than November, $612.48"
    );
    app.keys("left");
    assert!(!app.drawn("where-table-row-6"), "Food closed again");
    // [ is the month before: Enter's link then counts November.
    app.keys("[ enter");
    let Route::Transactions { query } = app.route() else {
        panic!("Enter opens Transactions");
    };
    assert!(query.contains("start=2026-11-01"), "{query}");
    assert!(query.contains("end=2026-11-30"), "{query}");
}

#[gpui::test]
fn pointer_only_walkthrough(cx: &mut TestAppContext) {
    let mut app = open(cx);
    // A click on a row with sub-categories opens it in place; a second closes it.
    app.click("where-table-row-1");
    assert!(app.drawn("where-table-row-7"));
    app.click("where-table-row-1");
    assert!(!app.drawn("where-table-row-6"));
    // Payees: the segmented control's second segment.
    app.click("where-view-1");
    app.click("where-table-row-0");
    assert_eq!(
        app.asked(),
        "Spending: Corner Grocer, 75%, $20.00 less than November, $150.00"
    );
    // The period's segments: Last month.
    app.click("period-1");
    // A row's link opens its transactions.
    app.click("tx-0");
    let Route::Transactions { query } = app.route() else {
        panic!("the link opens Transactions");
    };
    assert!(query.contains("payee=Corner+Grocer"), "{query}");
    assert!(query.contains("start=2026-11-01"), "{query}");
}

/// The query Enter on Where it went's first row opens Transactions with.
fn first_row_query(app: &mut App) -> String {
    app.click("where-table-row-0");
    app.keys("enter");
    let Route::Transactions { query } = app.route() else {
        panic!("Enter opens Transactions");
    };
    query
}

#[gpui::test]
fn the_accounts_filter_leaves_an_account_out_and_its_chip_brings_it_back(cx: &mut TestAppContext) {
    let mut app = open(cx);
    app.click("spending-accounts-button");
    assert!(app.drawn("spending-accounts-panel"));
    assert!(
        !app.drawn("spending-accounts-account-eq"),
        "virtual accounts are not listed"
    );
    app.click("spending-accounts-account-mort");
    app.keys("escape");
    assert!(!app.drawn("spending-accounts-panel"), "Esc closes the list");
    assert!(app.drawn("spending-accounts-chip-0"), "Without Mortgage");
    let query = first_row_query(&mut app);
    assert!(query.contains("exclude_accounts=mort"), "{query}");
    // Back to Spending: the filter is still applied; its chip removes it.
    app.keys("alt-left");
    app.click("spending-accounts-chip-0");
    assert!(!app.drawn("spending-accounts-chip-0"));
    let query = first_row_query(&mut app);
    assert!(!query.contains("exclude_accounts"), "{query}");
}

#[gpui::test]
fn only_these_counts_the_checked_accounts(cx: &mut TestAppContext) {
    let mut app = open(cx);
    app.click("spending-accounts-button");
    app.click("spending-accounts-mode-1");
    app.click("spending-accounts-account-card");
    app.click("spending-accounts-account-mort");
    app.keys("escape");
    let query = first_row_query(&mut app);
    assert!(query.contains("include_accounts=chk"), "{query}");
    assert!(!query.contains("include_accounts=card"), "{query}");
}

#[gpui::test]
fn custom_dates_set_the_period(cx: &mut TestAppContext) {
    let mut app = open(cx);
    app.click("spending-dates-button");
    assert!(app.drawn("spending-dates-panel"));
    // The fields start from the period shown; type over them.
    app.click("spending-dates-from");
    app.keys("ctrl-a");
    app.cx.simulate_input("12/1");
    app.click("spending-dates-to");
    app.keys("ctrl-a");
    app.cx.simulate_input("12/5");
    app.click("spending-dates-apply");
    assert!(!app.drawn("spending-dates-panel"), "Apply closes the panel");
    let query = first_row_query(&mut app);
    assert!(query.contains("start=2026-12-01"), "{query}");
    assert!(query.contains("end=2026-12-05"), "{query}");
}
