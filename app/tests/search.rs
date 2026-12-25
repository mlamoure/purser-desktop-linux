//! Search every account (issue #37) on synthetic data, through GPUI's test platform: the
//! palette's "Search…" opens the page with its field focused; typing searches every account once
//! it pauses; the results are the register's rows with their account; the keyboard-only path
//! (Enter to the results, j/k, Esc back to the field, Enter to open) and the pointer path (a
//! click opens) open the transaction in its account's register, selected; "Did you mean"; the
//! agent keys ask about the focused result. The desktop suite repeats the search, opening a
//! result, the keyboard path and Orca reading a result against the test server (the `search`
//! check).

use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext};
use gpui_component::Root;
use purser_desktop::commands;
use purser_desktop::config::Config;
use purser_desktop::nav::Route;
use purser_desktop::pages::account::AccountPage;
use purser_desktop::pages::search::SearchPage;
use purser_desktop::shell::{self, Shell};
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

struct App<'a> {
    shell: Entity<Shell>,
    cx: &'a mut VisualTestContext,
    report: PathBuf,
}

fn open(cx: &mut TestAppContext, rows: usize) -> App<'_> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    let report = std::env::temp_dir().join(format!(
        "purser-search-test-{}-{}.jsonl",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_file(&report);
    cx.update(|cx| {
        gpui_component::init(cx);
        let bindings = commands::key_bindings(cx);
        cx.bind_keys(bindings);
    });
    let slot: Rc<RefCell<Option<Entity<Shell>>>> = Rc::default();
    let config = Config {
        synthetic: true,
        memory_secrets: true,
        synthetic_rows: rows,
        report: Some(report.clone()),
        watch_desktop: false,
        ..Config::default()
    };
    let s = slot.clone();
    let (_root, vcx) = cx.add_window_view(move |window, cx| {
        let view = shell::build(config, window, cx);
        *s.borrow_mut() = Some(view.clone());
        Root::new(view, window, cx)
    });
    vcx.simulate_resize(gpui::size(gpui::px(1600.0), gpui::px(1400.0)));
    vcx.run_until_parked();
    let shell = slot.borrow().clone().expect("shell built");
    shell.update(vcx, |s, cx| s.connect_synthetic_agent(cx));
    vcx.run_until_parked();
    App {
        shell,
        cx: vcx,
        report,
    }
}

impl App<'_> {
    fn keys(&mut self, keys: &str) {
        self.cx.simulate_keystrokes(keys);
        self.cx.run_until_parked();
    }

    fn type_text(&mut self, text: &str) {
        self.cx.simulate_input(text);
        self.cx.run_until_parked();
    }

    /// Let the search's pause pass.
    fn pause(&mut self) {
        self.cx.executor().advance_clock(Duration::from_millis(300));
        self.cx.run_until_parked();
        self.cx.update(|window, cx| window.draw(cx).clear(cx));
        self.cx.run_until_parked();
    }

    fn click(&mut self, selector: impl Into<String>) {
        self.cx.update(|window, cx| window.draw(cx).clear(cx));
        let selector: &'static str = Box::leak(selector.into().into_boxed_str());
        let b = self
            .cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("nothing drawn as {selector:?}"));
        self.cx.executor().advance_clock(Duration::from_secs(1));
        self.cx.simulate_click(b.center(), Modifiers::none());
        self.cx.run_until_parked();
        // The account page reads its first page, then finds the row.
        self.cx.update(|window, cx| window.draw(cx).clear(cx));
        self.cx.run_until_parked();
    }

    fn drawn(&mut self, selector: impl Into<String>) -> bool {
        self.cx.update(|window, cx| window.draw(cx).clear(cx));
        let selector: &'static str = Box::leak(selector.into().into_boxed_str());
        self.cx.debug_bounds(selector).is_some()
    }

    fn route(&mut self) -> Route {
        let shell = self.shell.clone();
        self.cx.update(|_, cx| shell.read(cx).route(cx))
    }

    fn search(&mut self) -> Entity<SearchPage> {
        let shell = self.shell.clone();
        self.cx.update(|_, cx| {
            shell
                .read(cx)
                .page_view()
                .downcast::<SearchPage>()
                .expect("the search page")
        })
    }

    fn read<R>(&mut self, f: impl FnOnce(&SearchPage, &gpui::Window, &gpui::App) -> R) -> R {
        let page = self.search();
        self.cx.update(|window, cx| f(page.read(cx), window, cx))
    }

    fn account(&mut self) -> Entity<AccountPage> {
        let shell = self.shell.clone();
        self.cx.update(|_, cx| {
            shell
                .read(cx)
                .page_view()
                .downcast::<AccountPage>()
                .expect("the account page")
        })
    }

    /// The account page's focused row id, once it has found the row.
    fn account_focused_id(&mut self) -> Option<String> {
        self.cx.update(|window, cx| window.draw(cx).clear(cx));
        self.cx.run_until_parked();
        let page = self.account();
        self.cx
            .update(|_, cx| page.read(cx).focused_row().1.map(|t| t.id))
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

    /// The palette's "Search…", then a query.
    fn search_for(&mut self, q: &str) {
        self.keys("ctrl-k");
        self.type_text("Search…");
        self.keys("enter");
        assert!(matches!(self.route(), Route::Search { .. }));
        assert!(
            self.read(|p, w, cx| p.field_focused(w, cx)),
            "Search… opens the page with its field focused"
        );
        self.type_text(q);
        self.pause();
    }
}

impl Drop for App<'_> {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.report);
    }
}

#[gpui::test]
fn a_search_lists_every_accounts_matching_rows(cx: &mut TestAppContext) {
    let mut app = open(cx, 400);
    app.search_for("coffee");
    let total = app
        .read(|p, _, _| p.total())
        .expect("the results were read");
    assert!(total > 0);
    let results: Vec<_> = (0..total.min(200))
        .filter_map(|ix| app.read(|p, _, _| p.result(ix)))
        .collect();
    assert!(
        results
            .iter()
            .all(|t| t.payee.as_deref().unwrap_or("").contains("Coffee")),
        "every result matches"
    );
    let accounts: std::collections::HashSet<_> = results
        .iter()
        .filter_map(|t| t.account_path.clone())
        .collect();
    assert!(
        accounts.len() > 1,
        "results come from several accounts: {accounts:?}"
    );
    // Newest first, as the server lists them.
    assert!(results.windows(2).all(|w| w[0].date >= w[1].date));
    // A result is spoken with its account, after the register's order.
    let label = app.read(|p, _, cx| p.result_label(0, cx)).unwrap();
    assert!(
        label.starts_with("Contoso Coffee") || label.starts_with("Fourth Coffee"),
        "{label}"
    );
    assert!(label.contains(", in "), "{label}");
    assert!(app.drawn("search-result-0"));
    assert!(app.drawn("search-showing"));
    let read = app.events("search_results");
    assert_eq!(read.last().unwrap()["q"], "coffee");
}

/// The results share the register's cells (#49): with GPUI's test text system (every character
/// 0.6 em, as a monospace UI font), a result's date and amount fit their measured columns on
/// one line and no cell runs into the next.
#[gpui::test]
fn a_results_cells_keep_to_their_columns(cx: &mut TestAppContext) {
    let mut app = open(cx, 400);
    app.search_for("coffee");
    let id = app.read(|p, _, _| p.result(0)).expect("a result").id;
    for width in [1800.0, 1280.0] {
        app.cx
            .simulate_resize(gpui::size(gpui::px(width), gpui::px(1400.0)));
        for _ in 0..2 {
            app.cx.update(|window, cx| window.draw(cx).clear(cx));
            app.cx.run_until_parked();
        }
        let cells = app
            .events("row_cells")
            .into_iter()
            .rev()
            .find(|e| e["list"] == "search" && e["id"] == id.as_str())
            .map(|e| e["cells"].clone())
            .expect("the first result reported its cells");
        for name in ["date", "amount"] {
            let c = &cells[name];
            assert!(
                c["text_w"].as_f64().unwrap() <= c["w"].as_f64().unwrap() + 0.5,
                "the {name} is whole at {width}: {c}"
            );
            assert!(
                c["h"].as_f64().unwrap() < 1.5 * c["line_h"].as_f64().unwrap(),
                "the {name} is one line at {width}: {c}"
            );
        }
        let edge = |n: &str| {
            let x = cells[n]["x"].as_f64().unwrap();
            (x, x + cells[n]["w"].as_f64().unwrap())
        };
        let (row_l, row_r) = edge("row");
        let mut spans: Vec<(f64, f64, &str)> = ["date", "payee", "category", "amount", "account"]
            .into_iter()
            .map(|n| {
                let (l, r) = edge(n);
                (l, r, n)
            })
            .collect();
        spans.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
        for (l, r, n) in &spans {
            assert!(
                *l >= row_l - 0.5 && *r <= row_r + 0.5,
                "{n} is outside its row at {width}: {cells}"
            );
        }
        for w in spans.windows(2) {
            assert!(
                w[0].1 <= w[1].0 + 0.5,
                "{} runs into {} at {width}: {cells}",
                w[0].2,
                w[1].2
            );
        }
    }
}

#[gpui::test]
fn the_keyboard_opens_a_result_in_its_register(cx: &mut TestAppContext) {
    let mut app = open(cx, 400);
    app.search_for("coffee");
    // Enter in the field goes to the results; j/k move; Esc goes back to the field.
    app.keys("enter");
    assert!(app.read(|p, w, cx| p.results_focused(w, cx)));
    app.keys("j j j k");
    assert_eq!(app.read(|p, _, _| p.focused_result().0), 2);
    app.keys("escape");
    assert!(
        app.read(|p, w, cx| p.field_focused(w, cx)),
        "Esc goes back to the field"
    );
    app.keys("enter");
    assert!(app.read(|p, w, cx| p.results_focused(w, cx)));
    // `a` asks about the focused result.
    app.keys("a");
    let shell = app.shell.clone();
    let (_, label) = app
        .cx
        .update(|_, cx| shell.read(cx).question(cx))
        .expect("a asks about the result");
    assert!(label.starts_with("Transaction · "), "{label}");
    app.keys("escape");
    // `/` goes to the field too.
    app.keys("/");
    assert!(app.read(|p, w, cx| p.field_focused(w, cx)));
    app.keys("enter");
    // Enter opens the focused result in its account's register, selected.
    let (_, id) = app.read(|p, _, _| p.focused_result());
    let id = id.unwrap();
    let path = app.read(|p, _, _| p.result(2).unwrap().account_path);
    app.keys("enter");
    assert!(
        matches!(app.route(), Route::Account { .. }),
        "{:?}",
        app.route()
    );
    assert_eq!(app.account_focused_id().as_deref(), Some(id.as_str()));
    let opened = app.events("item_opened");
    assert_eq!(opened.last().unwrap()["page"], "search");
    let revealed = app.events("row_revealed");
    assert_eq!(revealed.last().unwrap()["id"], id.as_str());
    assert!(path.is_some());
}

#[gpui::test]
fn a_click_opens_a_result_deep_in_a_large_register(cx: &mut TestAppContext) {
    let mut app = open(cx, 5_000);
    app.search_for("payroll");
    let total = app.read(|p, _, _| p.total()).unwrap();
    // The oldest result in Everyday Checking, far past the register's first page.
    app.keys("enter end");
    app.cx.update(|window, cx| window.draw(cx).clear(cx));
    app.cx.run_until_parked();
    let (ix, id) = app.read(|p, _, _| p.focused_result());
    assert_eq!(ix, total - 1);
    let id = id.expect("the last page was read");
    app.click(format!("search-result-{ix}"));
    assert!(matches!(app.route(), Route::Account { .. }));
    assert_eq!(app.account_focused_id().as_deref(), Some(id.as_str()));
    let revealed = app.events("row_revealed");
    let how = revealed.last().unwrap()["how"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(["position", "day"].contains(&how.as_str()), "{how}");
}

#[gpui::test]
fn nothing_matching_offers_the_suggestion(cx: &mut TestAppContext) {
    let mut app = open(cx, 400);
    app.search_for("cofee");
    assert_eq!(app.read(|p, _, _| p.total()), Some(0));
    assert!(app.drawn("did-you-mean"));
    app.click("did-you-mean");
    app.pause();
    assert_eq!(app.read(|p, _, _| p.query().to_string()), "coffee");
    assert!(app.read(|p, _, _| p.total()).unwrap() > 0);
}

#[gpui::test]
fn the_sidebar_search_opens_the_results(cx: &mut TestAppContext) {
    let mut app = open(cx, 400);
    app.keys("/");
    app.type_text("coffee");
    app.keys("enter");
    assert_eq!(
        app.route(),
        Route::Search {
            query: "coffee".into()
        }
    );
    assert!(app.read(|p, w, cx| p.results_focused(w, cx)));
    assert!(app.read(|p, _, _| p.total()).unwrap() > 0);
}

#[gpui::test]
fn enter_right_after_end_opens_the_last_result_once_read(cx: &mut TestAppContext) {
    let mut app = open(cx, 5_000);
    app.search_for("payroll");
    let total = app.read(|p, _, _| p.total()).unwrap();
    assert!(total > 200, "the last result is on a page not read yet");
    // End then Enter at once: the last page is still being read when Enter arrives.
    app.keys("enter end enter");
    app.cx.update(|window, cx| window.draw(cx).clear(cx));
    app.cx.run_until_parked();
    app.cx.update(|window, cx| window.draw(cx).clear(cx));
    app.cx.run_until_parked();
    assert!(
        matches!(app.route(), Route::Account { .. }),
        "Enter opened the last result: {:?}",
        app.route()
    );
    let opened = app.events("item_opened");
    assert_eq!(opened.last().unwrap()["page"], "search");
}

fn open_transactions<'a>(cx: &'a mut TestAppContext, query: &str) -> App<'a> {
    let app = open(cx, 400);
    let query = query.to_string();
    app.cx
        .update(|w, cx| shell::navigate(Route::Transactions { query }, w, cx));
    app.cx.run_until_parked();
    app.cx.update(|window, cx| window.draw(cx).clear(cx));
    app.cx.run_until_parked();
    app
}

#[gpui::test]
fn transaction_posting_filters_show_while_applied_and_clear_from_their_chip(
    cx: &mut TestAppContext,
) {
    // No full page of include and exclude rows (finding T3): the posting-account filter shows
    // while a link applied it, as the web's popover, and its chip removes it.
    let mut app = open_transactions(cx, "status=pending");
    assert!(!app.drawn("transactions-accounts-button"));
    assert!(
        app.drawn("transactions-dates-button"),
        "one Any date control"
    );
    let mut app2 = app;
    app2.cx.update(|w, cx| {
        shell::navigate(
            Route::Transactions {
                query: "status=pending&exclude_account_types=loan".into(),
            },
            w,
            cx,
        )
    });
    app2.cx.run_until_parked();
    assert!(app2.drawn("transactions-accounts-button"));
    app2.click("transactions-accounts-chip-0");
    let Route::Transactions { query } = app2.route() else {
        panic!("transactions route")
    };
    let scope = purser_desktop::search::Filters::parse(&query);
    assert!(!scope.has("exclude_account_types", "loan"), "{query}");
    assert_eq!(scope.get("status"), "pending");
}

#[gpui::test]
fn a_multi_selection_opens_only_the_rows_chosen_in_order(cx: &mut TestAppContext) {
    let mut app = open(cx, 400);
    app.search_for("coffee");
    let expected = app.read(|p, _, _| [1, 0].map(|i| p.result(i).unwrap().id));
    // Space puts the focused row in the selection; the bar appears with it.
    assert!(!app.drawn("selection-bar"));
    app.keys("enter j space k space");
    let (n, f) = app.read(|p, w, cx| (p.selection_len(), p.results_focused(w, cx)));
    assert_eq!((n, f), (2, true));
    assert!(app.drawn("selection-bar"));
    app.click("inspect-0");
    let Route::Selection { ids, .. } = app.route() else {
        panic!("selected rows")
    };
    assert_eq!(ids, expected);
}

#[gpui::test]
fn transactions_rows_act_with_the_registers_menu_and_sheets(cx: &mut TestAppContext) {
    // Finding T1: the register's row menu, its sheets and its questions, on Transactions,
    // without leaving the page.
    let mut app = open_transactions(cx, "q=coffee");
    app.click("search-result-1");
    let Route::Transactions { query } = app.route() else {
        panic!("a click selects the row")
    };
    assert!(query.contains("offset=1"));
    // Enter opens the row's menu: History, Change category…, the row's actions.
    app.keys("enter");
    assert!(app.drawn("row-menu"), "the register's menu");
    assert!(app.drawn("menu-history"));
    assert!(app.drawn("menu-category"));
    assert!(
        !app.drawn("open-register"),
        "nothing opens the register to act"
    );
    app.click("menu-history");
    assert!(app.drawn("row-sheet"), "History in the side sheet");
    assert!(
        matches!(app.route(), Route::Transactions { .. }),
        "still here"
    );
    // Esc closes the sheet and leaves the list.
    app.keys("escape");
    assert!(!app.drawn("row-sheet"));
    // The ⋯ button opens the same menu.
    app.click("result-1-more");
    assert!(app.drawn("menu-history"));
    app.keys("escape");
    // The account's name opens its register at the row.
    app.click("result-1-account");
    assert!(matches!(app.route(), Route::Account { .. }));
}

/// Match the first planned transfer on Transactions: its answer offers a bank text.
fn match_on_transactions(app: &mut App) {
    app.keys("home enter");
    app.click("menu-paid");
    app.click("sheet-save");
    assert!(app.drawn("bank-text-offer"));
}

/// Add and No thanks on Transactions give the keyboard back to the list (purser#1622).
#[gpui::test]
fn a_bank_text_offer_on_transactions_gives_the_focus_back(cx: &mut TestAppContext) {
    let mut app = open(cx, 40);
    let go = |app: &mut App, route: Route| {
        app.cx.update(|w, cx| shell::navigate(route, w, cx));
        app.cx.run_until_parked();
    };
    let checking = Route::Account {
        id: "syn-checking".into(),
        name: "Everyday Checking".into(),
    };
    go(&mut app, checking);
    let page = app.account();
    app.cx.update(|_, cx| {
        let add = |mut body: serde_json::Value| {
            body["account"] = "assets.checking".into();
            page.read(cx).synthetic_write("POST", "/transactions", body);
        };
        for amount in ["-55.00", "-56.00"] {
            add(
                serde_json::json!({"category": "[assets.savings]", "amount": amount,
                "payee": "Cedar Pot", "status": "expected"}),
            );
            add(
                serde_json::json!({"amount": amount, "payee": "Online transfer",
                "status": "posted"}),
            );
        }
    });
    let query = "q=Cedar Pot".to_string();
    go(&mut app, Route::Transactions { query });
    for button in ["bank-text-offer-close", "bank-text-offer-add"] {
        match_on_transactions(&mut app);
        app.click(button);
        assert!(!app.drawn("bank-text-offer"), "{button}");
        assert!(app.read(|p, w, cx| p.results_focused(w, cx)), "{button}");
        app.keys("j");
        let Route::Transactions { query } = app.route() else {
            panic!("still on Transactions")
        };
        assert!(query.contains("offset=1"), "{button}: {query}");
    }
}

#[gpui::test]
fn add_transaction_on_transactions_has_an_account_field_and_stays(cx: &mut TestAppContext) {
    // Finding T4: the sheet asks for the account and the page keeps its filters.
    let mut app = open_transactions(cx, "q=coffee");
    app.keys("n");
    assert!(app.drawn("add-form"), "Add transaction's sheet");
    assert!(app.drawn("add-account-field"), "its Account field");
    assert!(matches!(app.route(), Route::Transactions { query } if query.contains("coffee")));
    app.keys("escape");
    assert!(!app.drawn("add-form"));
}

#[gpui::test]
fn a_recommendation_previews_itself_on_transactions_too(cx: &mut TestAppContext) {
    let account = purser_desktop::model::synthetic_api_accounts()[0]
        .id
        .clone();
    let mut app = open_transactions(cx, &format!("account={account}"));
    app.keys("home");
    let mut rows = 0;
    while !app.drawn("recommendation-card") {
        rows += 1;
        assert!(rows < 60, "a row with a recommended match or transfer");
        app.keys("j");
    }
    // Esc closes the card and leaves the row; moving away and back opens it again.
    app.keys("escape");
    assert!(!app.drawn("recommendation-card"));
    assert!(matches!(app.route(), Route::Transactions { .. }));
    app.keys("j k");
    assert!(app.drawn("recommendation-card"));
}

// ---- the selection's total (server #1590) --------------------------------------------------------

#[gpui::test]
fn the_selection_bar_totals_what_is_selected(cx: &mut TestAppContext) {
    use purser_desktop::bills::form::{from_units, to_units};
    let mut app = open_transactions(cx, "q=coffee&account=syn-checking");
    let settle = |app: &mut App| {
        app.cx
            .executor()
            .advance_clock(purser_desktop::pages::selection_total::SETTLE);
        app.cx.run_until_parked();
    };
    let words = |app: &mut App| app.read(|p, _, cx| p.selection_words(cx));
    app.keys("space shift-j shift-j");
    assert!(app.drawn("selection-bar"));
    assert_eq!(
        words(&mut app),
        "3 selected · Adding up…",
        "the count at once"
    );
    settle(&mut app);
    let units = (0..3)
        .map(|ix| app.read(|p, _, _| p.result(ix)).unwrap())
        .map(|t| to_units(t.amount.as_deref().unwrap()).unwrap())
        .sum();
    let total = purser_desktop::money::Amount::parse(&from_units(units))
        .unwrap()
        .display();
    assert_eq!(words(&mut app), format!("3 selected · {total}"));
    // The status line does not repeat what the bar says: one total on screen.
    assert!(app.drawn("selection-total"));
    let asked = app.events("selection_total");
    assert_eq!(asked.len(), 1, "one request for the settled selection");

    // One row out: the count follows at once, the figure once the server answers.
    app.keys("space");
    assert!(words(&mut app).starts_with("2 selected"));
    settle(&mut app);
    assert_ne!(words(&mut app), format!("2 selected · {total}"));
    app.click("clear-marks");
    assert!(!app.drawn("selection-bar"));
    settle(&mut app);
    assert_eq!(
        app.events("selection_total").len(),
        2,
        "nothing to ask about"
    );
}

#[gpui::test]
fn select_all_takes_every_match_only_to_add_them_up(cx: &mut TestAppContext) {
    let mut app = open_transactions(cx, "q=coffee");
    let total = app.read(|p, _, _| p.total()).unwrap();
    app.keys("space");
    assert!(app.drawn("batch"));
    app.click("select-all");
    app.cx
        .executor()
        .advance_clock(purser_desktop::pages::selection_total::SETTLE);
    app.cx.run_until_parked();
    let words = |app: &mut App| app.read(|p, _, cx| p.selection_words(cx));
    let shown = purser_desktop::register::window::thousands(total);
    let said = words(&mut app);
    assert!(
        said.starts_with(&format!("All {shown} selected · ")),
        "{said}"
    );
    assert!(!said.contains("Adding up"), "{said}");
    // What changes or opens rows takes the ones chosen one by one.
    assert!(!app.drawn("batch"));
    assert!(!app.drawn("inspect-0"));
    // Space takes the focused row out, and in again.
    app.keys("space");
    let fewer = purser_desktop::register::window::thousands(total - 1);
    assert!(words(&mut app).starts_with(&format!("{fewer} selected")));
    app.keys("space");
    assert!(words(&mut app).starts_with("All "));
    app.click("clear-marks");
    assert!(!app.drawn("selection-bar"));
}

// ---- sorting by a column (server #1589) ----------------------------------------------------------

impl App<'_> {
    fn sort(&mut self, column: &str) {
        self.click(format!("results-sort-{column}"));
    }

    fn payees(&mut self, n: usize) -> Vec<String> {
        (0..n)
            .map(|ix| self.read(|p, _, _| p.result(ix)).expect("a result"))
            .map(|t| t.payee.unwrap_or_default().to_lowercase())
            .collect()
    }
}

#[gpui::test]
fn a_header_sorts_transactions_and_its_filters_stay(cx: &mut TestAppContext) {
    let mut app = open_transactions(cx, "account=syn-checking");
    let total = app.read(|p, _, _| p.total());
    app.keys("space j space");
    let marked = app.read(|p, _, cx| p.selection_words(cx));
    assert!(marked.starts_with("2 selected"));
    app.sort("payee");
    let up = app.payees(50);
    assert!(up.is_sorted());
    assert_eq!(app.read(|p, _, _| p.total()), total);
    assert!(
        app.read(|p, _, cx| p.selection_words(cx))
            .starts_with("2 selected")
    );
    let Route::Transactions { query } = app.route() else {
        panic!("still on Transactions")
    };
    assert!(query.contains("account=syn-checking"), "{query}");
    assert!(query.contains("sort=payee&direction=asc"), "{query}");
    app.sort("payee");
    let down = app.payees(50);
    assert!(down.is_sorted_by(|a, b| a >= b));
    assert_eq!(app.read(|p, _, _| p.scope_words()), "Every account.");
    app.click("results-sort-date");
    assert_eq!(
        app.read(|p, _, _| p.scope_words()),
        "Every account, newest first."
    );
    let Route::Transactions { query } = app.route() else {
        panic!("still on Transactions")
    };
    assert!(!query.contains("sort"), "{query}");
}

#[gpui::test]
fn search_sorts_too_and_back_keeps_it(cx: &mut TestAppContext) {
    let mut app = open(cx, 400);
    app.cx.update(|w, cx| {
        shell::navigate(
            Route::Search {
                query: "coffee".into(),
            },
            w,
            cx,
        )
    });
    app.pause();
    app.sort("amount");
    let first = app.read(|p, _, _| p.result(0)).expect("a result").id;
    let sorted = app.read(|p, _, _| p.order());
    assert!(!sorted.is_usual());
    app.cx
        .update(|w, cx| shell::navigate(Route::Overview, w, cx));
    app.cx.run_until_parked();
    app.keys("alt-left");
    app.pause();
    assert_eq!(app.read(|p, _, _| p.order()), sorted);
    assert_eq!(app.read(|p, _, _| p.result(0)).expect("a result").id, first);
}
