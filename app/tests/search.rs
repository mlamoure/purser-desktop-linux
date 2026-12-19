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
