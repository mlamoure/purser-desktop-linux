//! Pointer workflows through the real pages and shell, with deterministic reads and no server.
use gpui::{Modifiers, TestAppContext, VisualTestContext};
use gpui_component::Root;
use purser_desktop::{
    config::{Config, StartPage},
    nav::Route,
    reads::{self, OnBody, ReadSource},
    shell,
};
use serde_json::json;
use std::{cell::Cell, rc::Rc};

#[derive(Default)]
struct Fixture(Cell<u64>);

/// A spending summary whose answer inside a category is that category's own rows: its group
/// comes back under the category's own key (P4). The categories are the synthetic chart's.
#[derive(Default)]
struct Dining(Cell<u64>);

impl ReadSource for Dining {
    fn watch(&self, path: &str, on_body: OnBody, cx: &mut gpui::App) -> u64 {
        let (route, query) = path.split_once('?').unwrap_or((path, ""));
        let value = match route {
            "/clock" => json!({"ledger_today":"2026-12-13"}),
            "/auth/me" => json!({"scopes":[]}),
            "/spending/summary" if query.contains("category=expenses.food") => {
                json!({"groups":[{"key":"expenses.food","name":"Food","total":"612.48",
                "has_children":false}],"group_count":1,"grand_total":"612.48","truncated":false})
            }
            "/spending/summary" => json!({"groups":[{"key":"expenses.food","name":"Food",
                "total":"612.48","has_children":true}],"group_count":1,"grand_total":"612.48",
                "truncated":false}),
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

impl ReadSource for Fixture {
    fn watch(&self, path: &str, on_body: OnBody, cx: &mut gpui::App) -> u64 {
        let value = match path.split('?').next().unwrap() {
            "/clock" => json!({"ledger_today":"2024-02-29"}),
            "/categories" => {
                json!([{"name":"Expenses","path":"expenses","id":"expense-id","type":"expense"}])
            }
            "/auth/me" => json!({"scopes":[]}),
            "/spending/summary" => json!({"groups":[],"group_count":0}),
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

fn open(cx: &mut TestAppContext, route: Route) -> &mut VisualTestContext {
    open_with(cx, route, Rc::new(Fixture::default()))
}

fn open_with(
    cx: &mut TestAppContext,
    route: Route,
    source: Rc<dyn ReadSource>,
) -> &mut VisualTestContext {
    cx.update(gpui_component::init);
    let config = Config {
        synthetic: true,
        synthetic_rows: 20,
        memory_secrets: true,
        watch_desktop: false,
        start: Some(StartPage::Route(route)),
        ..Config::default()
    };
    let (_, view) = cx.add_window_view(move |window, cx| {
        let shell = shell::build(config, window, cx);
        Root::new(shell, window, cx)
    });
    view.run_until_parked();
    view.update(|_, cx| reads::set_source(source, cx));
    view.run_until_parked();
    view
}

fn click(cx: &mut VisualTestContext, selector: &'static str) {
    let target = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("missing control {selector}"));
    cx.simulate_click(target.center(), Modifiers::none());
    cx.run_until_parked();
}
#[gpui::test]
fn custom_spending_dates_open_and_close(cx: &mut TestAppContext) {
    let view = open(cx, Route::Spending);
    click(view, "spending-dates-button");
    assert!(view.debug_bounds("spending-dates-panel").is_some());
    click(view, "spending-dates-cancel");
    assert!(view.debug_bounds("spending-dates-panel").is_none());
}
#[gpui::test]
fn blank_budget_name_keeps_the_form_open_until_cancelled(cx: &mut TestAppContext) {
    let view = open(cx, Route::Budgets);
    click(view, "new-budget");
    assert!(view.debug_bounds("budget-name").is_some());
    click(view, "budget-sheet-save");
    assert!(view.debug_bounds("budget-name-error").is_some());
    click(view, "budget-sheet-cancel");
    assert!(view.debug_bounds("new-budget").is_some());
    assert!(view.debug_bounds("budget-name").is_none());
}
#[gpui::test]
fn add_category_validates_before_requesting_a_write(cx: &mut TestAppContext) {
    let view = open(
        cx,
        Route::Settings {
            section: "categories".into(),
        },
    );
    // The first root's ⋯ (L104): its menu adds a group in the side sheet.
    click(view, "cat-0-more");
    click(view, "menu-add");
    assert!(view.debug_bounds("category-name").is_some());
    click(view, "rules-sheet-save");
    assert!(view.debug_bounds("rules-sheet-error").is_some());
    click(view, "rules-sheet-cancel");
    assert!(view.debug_bounds("category-name").is_none());
}

#[gpui::test]
fn only_an_administrator_is_offered_a_new_token(cx: &mut TestAppContext) {
    // Not signed in to a server here: nobody is known to be an administrator, so the page's
    // main action (Create API token…, L105) is not offered. The sheet's own walkthrough is in
    // `pages::access`'s tests.
    let view = open(
        cx,
        Route::Settings {
            section: "agents".into(),
        },
    );
    assert!(view.debug_bounds("access-add").is_none());
    assert!(view.debug_bounds("access-sheet").is_none());
}

#[gpui::test]
fn filtered_transactions_return_to_the_actual_spending_view(cx: &mut TestAppContext) {
    let view = open(cx, Route::Spending);
    view.update(|w, cx| {
        shell::navigate(
            Route::Transactions {
                query: "category=expenses".into(),
            },
            w,
            cx,
        )
    });
    view.run_until_parked();
    // Back (L80) returns to Spending.
    click(view, "nav-back");
    assert!(view.debug_bounds("spending-dates-button").is_some());
    view.update(|w, cx| {
        shell::navigate(
            Route::Transactions {
                query: String::new(),
            },
            w,
            cx,
        )
    });
    view.run_until_parked();
    // Back is always there once there is a page before this one.
    assert!(view.debug_bounds("nav-back").is_some());
}

#[gpui::test]
fn a_categorys_own_rows_are_named_and_not_linked_to_the_subtree(cx: &mut TestAppContext) {
    let view = open_with(cx, Route::Spending, Rc::new(Dining::default()));
    view.update(|w, cx| w.draw(cx).clear(cx));
    // Where it went's second row is Food (the synthetic chart's); it opens in place.
    assert!(
        view.debug_bounds("tx-1").is_some(),
        "Food lists its transactions"
    );
    click(view, "where-table-row-1");
    view.update(|w, cx| w.draw(cx).clear(cx));
    assert!(
        view.debug_bounds("where-table-row-2").is_some(),
        "Food's own rows open under it"
    );
    assert!(
        view.debug_bounds("tx-2").is_none(),
        "the category's own rows: no link that would list the whole subtree"
    );
    assert!(view.debug_bounds("tx-1").is_some(), "Food keeps its link");
}
