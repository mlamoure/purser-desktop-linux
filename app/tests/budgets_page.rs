//! In-process walkthroughs of Budgets (issue #81, P4) on a deterministic budget: one table,
//! the amount edited in its cell, the row's menu, Manage, the sheet's forms.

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
    category: &str,
    parent: Option<&str>,
    budget: &str,
    actual: &str,
    left: &str,
    state: &str,
) -> Value {
    json!({"category": category, "category_id": "00000000-0000-0000-0000-000000000000",
        "kind": "expense", "period": "monthly", "parent": parent, "top_most": parent.is_none(),
        "carved_from": null, "carved_out": [], "covered_from": null, "covered_to": null,
        "budget": budget, "actual": actual, "variance": left, "expected_to_date": null,
        "vs_expected": null, "scheduled_remaining": null, "left": left, "days_remaining": null,
        "per_day": null, "state": state, "ytd": {"variance": left}, "everything_else": null})
}

fn own(category: &str, amount: &str) -> Value {
    json!({"category": category, "category_id": "00000000-0000-0000-0000-000000000000",
        "kind": "expense", "period": "monthly", "amount": amount, "month_amounts": null,
        "effective_from": "2026-10-01", "ended": false, "next_change": null,
        "versions": [{"effective_from": "2026-10-01", "period": "monthly", "amount": amount,
                      "month_amounts": null}]})
}

#[derive(Default)]
struct Fixture(Cell<u64>);

impl ReadSource for Fixture {
    fn watch(&self, path: &str, on_body: OnBody, cx: &mut gpui::App) -> u64 {
        let route = path.split('?').next().unwrap_or(path);
        let budget = json!({"id": "b1", "name": "Household", "notes": null,
            "starts_on": "2026-10-01", "is_active": true, "archived_at": null});
        let value = match route {
            "/clock" => json!({"ledger_today": "2026-12-13"}),
            "/categories" => json!([
                {"path": "expenses.dining", "name": "Dining"},
                {"path": "expenses.dining.coffee", "name": "Coffee"},
                {"path": "expenses.groceries", "name": "Groceries"},
                {"path": "expenses.travel", "name": "Travel"}
            ]),
            "/budgets" => json!([budget]),
            "/budgets/b1" => {
                let mut d = budget.clone();
                d["lines"] = json!([
                    own("expenses.dining", "75.00"),
                    own("expenses.dining.coffee", "10.00"),
                    own("expenses.groceries", "300.00")
                ]);
                d["upcoming_lines"] = json!([]);
                d
            }
            "/budgets/b1/status" => {
                let mut dining = line("expenses.dining", None, "75.00", "105.62", "-30.62", "over");
                dining["everything_else"] =
                    json!({"budget": "65.00", "actual": "99.37", "variance": "-34.37"});
                json!({"budget": budget, "view": "month", "period": "2026-12",
                    "start": "2026-12-01", "end": "2026-12-31", "ledger_day": "2026-12-13",
                    "paced": false, "prorated": false, "category": null, "headline": "",
                    "lines": [dining,
                        line("expenses.dining.coffee", Some("expenses.dining"), "10.00", "6.25", "3.75", "on_track"),
                        line("expenses.groceries", None, "300.00", "251.35", "48.65", "on_track")],
                    "yearly_lines": [], "warnings": [],
                    "totals": {"income": {"budget": "0", "actual": "0", "variance": "0", "scheduled_remaining": null, "left": "0"},
                        "expense": {"budget": "375.00", "actual": "356.97", "variance": "18.03",
                            "scheduled_remaining": null, "left": "18.03", "days_remaining": null, "per_day": null},
                        "net": {"budget": "-375.00", "actual": "-356.97"}},
                    "yearly_totals": null,
                    "unbudgeted": {"total": "1286.51", "categories": [{"category": "expenses.travel", "actual": "1286.51"}],
                        "category_count": 1, "truncated": false},
                    "balance_adjustments": null})
            }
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
        start: Some(StartPage::Route(Route::Budgets)),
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
    vcx.update(|_, cx| reads::set_source(Rc::new(Fixture::default()), cx));
    vcx.run_until_parked();
    vcx.update(|w, cx| w.draw(cx).clear(cx));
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
}

#[gpui::test]
fn one_table_with_children_everything_else_and_totals(cx: &mut TestAppContext) {
    let mut app = open(cx);
    assert_eq!(app.route(), Route::Budgets);
    // Spending heading, Dining, Coffee under it, Everything else in Dining, Groceries, the total.
    for row in 0..6 {
        let name: &'static str = Box::leak(format!("budget-lines-row-{row}").into_boxed_str());
        assert!(app.drawn(name), "row {row}");
    }
    assert!(app.drawn("budget-amount-expenses.groceries"));
    assert!(app.drawn("budget-more-expenses.dining"));
    assert!(app.drawn("new-budget"));
}

#[gpui::test]
fn enter_edits_the_amount_in_its_cell_and_esc_cancels(cx: &mut TestAppContext) {
    let mut app = open(cx);
    app.click("budget-lines-row-4");
    app.keys("enter");
    assert!(
        app.drawn("budget-amount-expenses.dining"),
        "other rows keep their amount"
    );
    assert!(
        !app.drawn("budget-amount-expenses.groceries"),
        "Groceries' amount is a field now"
    );
    app.keys("escape");
    assert!(app.drawn("budget-amount-expenses.groceries"), "Esc cancels");
    // Enter, a new amount, Enter: the field closes (the write needs a server) and the focus
    // moves down; nothing else opens for editing.
    app.keys("enter");
    app.cx.simulate_input("310");
    // (The Enter that opened the field is ignored for a moment: an input method can repeat it.)
    std::thread::sleep(std::time::Duration::from_millis(350));
    app.keys("enter");
    assert!(app.drawn("budget-amount-expenses.groceries"));
    assert!(app.drawn("budget-amount-expenses.dining"));
    assert!(app.drawn("budget-amount-expenses.dining.coffee"));
}

#[gpui::test]
fn the_rows_menu_and_manage(cx: &mut TestAppContext) {
    let mut app = open(cx);
    app.click("budget-more-expenses.groceries");
    assert!(app.drawn("budget-line-menu"));
    assert!(app.drawn("menu-ask"));
    assert!(app.drawn("menu-month-only"));
    assert!(app.drawn("menu-seasonal"));
    assert!(app.drawn("menu-remove"));
    app.keys("escape");
    assert!(!app.drawn("budget-line-menu"));
    // The Menu key opens the focused row's menu.
    app.click("budget-lines-row-1");
    app.keys("menu");
    assert!(app.drawn("budget-line-menu"));
    app.keys("escape");
    // Manage: Delete is shown, switched off, on the active budget.
    app.click("budget-manage-button");
    assert!(app.drawn("budget-manage"));
    assert!(app.drawn("menu-rename"));
    assert!(app.drawn("menu-delete"));
    app.click("menu-delete");
    assert!(
        app.drawn("budget-manage"),
        "a switched-off item does nothing"
    );
    app.keys("escape");
    // Rename opens in the sheet with the name filled in.
    app.click("budget-manage-button");
    app.click("menu-rename");
    assert!(app.drawn("budget-rename"));
    app.click("budget-sheet-cancel");
    assert!(!app.drawn("budget-rename"));
}

#[gpui::test]
fn remove_asks_first_and_starts_on_cancel(cx: &mut TestAppContext) {
    let mut app = open(cx);
    app.click("budget-more-expenses.groceries");
    app.click("menu-remove");
    assert!(app.drawn("budget-confirm-cancel"));
    app.keys("escape");
    assert!(!app.drawn("budget-confirm-cancel"));
}

#[gpui::test]
fn brackets_step_the_month_and_this_month_comes_back(cx: &mut TestAppContext) {
    let mut app = open(cx);
    assert!(!app.drawn("current-budget-period"));
    app.click("budget-lines-row-1");
    app.keys("[");
    assert!(
        app.drawn("current-budget-period"),
        "This month shows on November"
    );
    app.click("current-budget-period");
    assert!(!app.drawn("current-budget-period"));
}

#[gpui::test]
fn add_a_category_needs_a_category_and_an_amount(cx: &mut TestAppContext) {
    let mut app = open(cx);
    app.click("add-category");
    assert!(app.drawn("budget-add-category"));
    app.click("budget-sheet-save");
    assert!(app.drawn("budget-sheet-error"));
    app.keys("escape");
    assert!(!app.drawn("budget-add-category"));
}

#[gpui::test]
fn an_open_field_stays_open_while_nothing_is_pressed(cx: &mut TestAppContext) {
    let mut app = open(cx);
    app.click("budget-lines-row-4");
    app.keys("enter");
    assert!(!app.drawn("budget-amount-expenses.groceries"));
    app.cx
        .executor()
        .advance_clock(std::time::Duration::from_secs(3));
    app.cx.run_until_parked();
    assert!(
        !app.drawn("budget-amount-expenses.groceries"),
        "the field is still open"
    );
}
