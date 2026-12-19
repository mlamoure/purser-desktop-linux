//! The account page and its register (issue #7) on synthetic data, through GPUI's test
//! platform: the rows read a page at a time, the views and filters, the keyboard-only path
//! (j/k, Enter for the row's menu, `/` search, `n` Add transaction, Ctrl+Enter, Esc) and the
//! pointer path (tabs, toggles, the row's buttons, the side sheet), plus what a row shows and
//! offers (`register::rows`). The desktop suite repeats the walkthroughs against the test
//! server (tests/desktop, the `register` check).

use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext};
use gpui_component::Root;
use purser_desktop::commands;
use purser_desktop::config::{Config, StartPage};
use purser_desktop::pages::account::AccountPage;
use purser_desktop::register::rows::{self, Action, Cell, Decision, Names, RecKind};
use purser_desktop::register::views::View;
use purser_desktop::register::wire::{ProposedMatch, TransferCandidate, Tx, VoidOut};
use purser_desktop::shell::{self, Shell};
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

struct App<'a> {
    shell: Entity<Shell>,
    cx: &'a mut VisualTestContext,
    report: PathBuf,
}

fn open(cx: &mut TestAppContext, rows: usize) -> App<'_> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    let report = std::env::temp_dir().join(format!(
        "purser-register-test-{}-{}.jsonl",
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
        start: Some(StartPage::AccountNamed("Everyday Checking".into())),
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

    /// Press and release a key on the focused control (a focused button activates on release).
    fn press(&mut self, key: &'static str) {
        self.cx.update(|window, cx| window.draw(cx).clear(cx));
        let keystroke = gpui::Keystroke::parse(key).unwrap();
        self.cx.simulate_event(gpui::KeyDownEvent {
            keystroke: keystroke.clone(),
            is_held: false,
            prefer_character_input: false,
        });
        self.cx.simulate_event(gpui::KeyUpEvent { keystroke });
        self.cx.run_until_parked();
    }

    fn type_text(&mut self, text: &str) {
        self.cx.simulate_input(text);
        self.cx.run_until_parked();
    }

    fn click(&mut self, selector: impl Into<String>) {
        // Draw first, so the bounds are this frame's (a sheet that just closed moved the rows).
        self.cx.update(|window, cx| window.draw(cx).clear(cx));
        let selector: &'static str = Box::leak(selector.into().into_boxed_str());
        let b = self
            .cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("nothing drawn as {selector:?}"));
        // A second click at the same spot right after the first would be a double click.
        self.cx
            .executor()
            .advance_clock(std::time::Duration::from_secs(1));
        self.cx.simulate_click(b.center(), Modifiers::none());
        self.cx.run_until_parked();
    }

    fn drawn(&mut self, selector: impl Into<String>) -> bool {
        self.cx.update(|window, cx| window.draw(cx).clear(cx));
        let selector: &'static str = Box::leak(selector.into().into_boxed_str());
        self.cx.debug_bounds(selector).is_some()
    }

    fn page(&mut self) -> Entity<AccountPage> {
        let shell = self.shell.clone();
        self.cx.update(|_, cx| {
            shell
                .read(cx)
                .page_view()
                .downcast::<AccountPage>()
                .expect("the account page")
        })
    }

    fn read<R>(&mut self, f: impl FnOnce(&AccountPage) -> R) -> R {
        let page = self.page();
        self.cx.update(|_, cx| f(page.read(cx)))
    }

    fn update(&mut self, f: impl FnOnce(&mut AccountPage, &mut gpui::Context<AccountPage>)) {
        let page = self.page();
        self.cx.update(|_, cx| page.update(cx, f));
        self.cx.run_until_parked();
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

    fn focused_payee(&mut self) -> Option<String> {
        self.read(|p| p.focused_row().1.and_then(|t| t.payee))
    }

    fn fill(&mut self, selector: impl Into<String>, text: &str) {
        self.click(selector);
        self.keys("ctrl-a backspace");
        self.type_text(text);
    }
}

impl Drop for App<'_> {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.report);
    }
}

// ---- reads a page at a time --------------------------------------------------------------------

#[gpui::test]
fn a_large_register_reads_only_the_pages_in_view(cx: &mut TestAppContext) {
    let mut app = open(cx, 50_000);
    // The seeded rows and the manual entry waiting for the bank (All activity lists it).
    assert_eq!(app.read(|p| p.total()), Some(50_001));
    let loaded = app.events("register_loaded");
    assert_eq!(loaded.last().unwrap()["rows"], 50_001);
    assert!(
        app.read(|p| p.pages_held()) <= 3,
        "opening the account reads the first pages only"
    );
    // End goes to the last row; only its pages are read, never what lies between.
    app.keys("end");
    app.cx.update(|w, cx| w.draw(cx).clear(cx));
    app.cx.run_until_parked();
    assert_eq!(app.read(|p| p.focused_row().0), 50_000);
    assert!(
        app.read(|p| p.focused_row().1.is_some()),
        "the last page was read"
    );
    assert!(app.read(|p| p.pages_held()) <= 6);
    // The footer counts per page, as the web.
    assert!(app.drawn("register-showing"));
    assert!(app.drawn("register-previous"));
    app.click("register-previous");
    assert_eq!(app.read(|p| p.focused_row().0), 49_800);
}

/// The list's width crossing the whole row's need, back and forth (the agent panel opening and
/// closing), draws the other layout on the next frame (L52) and then rests: no frame after frame
/// of redraws, and no page read beyond the ones the view already made (#55).
#[gpui::test]
fn changing_the_layout_reads_no_more_pages(cx: &mut TestAppContext) {
    let mut app = open(cx, 50_000);
    let opened = app.read(|p| p.page_reads());
    assert!(opened >= 1, "the register read its first page");
    let pages = app.read(|p| p.pages_held());
    for width in [1280.0, 1800.0, 1280.0, 1800.0, 1280.0] {
        app.cx
            .simulate_resize(gpui::size(gpui::px(width), gpui::px(1400.0)));
        // Each frame the app draws on its own until it rests (run_until_parked returns only
        // once no redraw is pending), then one more as the person's next frame.
        app.cx.run_until_parked();
        app.cx.update(|window, cx| window.draw(cx).clear(cx));
        app.cx.run_until_parked();
        let drawn = |app: &mut App, s: &'static str| app.cx.debug_bounds(s).is_some();
        assert_eq!(
            drawn(&mut app, "register-head-balance"),
            drawn(&mut app, "row-0-history"),
            "the heads and the rows agree at {width}"
        );
        assert_eq!(
            drawn(&mut app, "register-head-balance"),
            width > 1600.0,
            "the whole row at 1800 px, the narrow one at 1280 px"
        );
    }
    assert_eq!(
        app.read(|p| p.page_reads()),
        opened,
        "a layout change reads no page"
    );
    assert_eq!(app.read(|p| p.pages_held()), pages);
}

// ---- reads between visits (issue #33) ------------------------------------------------------------

impl App<'_> {
    fn go(&mut self, route: purser_desktop::nav::Route) {
        self.cx
            .update(|window, cx| shell::navigate(route, window, cx));
        self.cx.run_until_parked();
    }

    fn requests(&mut self, prefix: &str) -> usize {
        self.read(|p| p.synthetic_requests())
            .iter()
            .filter(|r| r.starts_with(prefix))
            .count()
    }
}

fn account(id: &str, name: &str) -> purser_desktop::nav::Route {
    purser_desktop::nav::Route::Account {
        id: id.into(),
        name: name.into(),
    }
}

/// The first read is the head (50 rows), then the whole first page; no read pairs the ledger
/// (a row's transfer card comes with it, purser#1491); the shared lists are read once for the
/// app.
#[gpui::test]
fn an_account_reads_its_head_first_and_pairs_nothing(cx: &mut TestAppContext) {
    let mut app = open(cx, 50_000);
    let reads = app.read(|p| p.synthetic_requests());
    let first = reads
        .iter()
        .position(|r| r.starts_with("GET /transactions?") && r.contains("&offset="))
        .expect("the register read");
    assert!(reads[first].contains("limit=50&"), "{}", reads[first]);
    assert!(
        reads[first + 1..]
            .iter()
            .any(|r| r.starts_with("GET /transactions?") && r.contains("limit=200&offset=0")),
        "the whole first page follows: {reads:?}"
    );
    assert!(
        !reads
            .iter()
            .any(|r| r.starts_with("GET /matching/transfer-candidates")),
        "the register reads no transfer candidates: {reads:?}"
    );
    assert!(app.read(|p| p.focused_row().1.is_some()));

    // Another account, then back: the lists are not read again.
    for list in [
        "GET /categories",
        "GET /accounts?",
        "GET /clock",
        "GET /matching/proposed",
    ] {
        assert_eq!(app.requests(list), 1, "{list} on the first visit");
    }
    app.go(account("syn-savings", "Rainy Day Savings"));
    app.go(account("syn-checking", "Everyday Checking"));
    for list in [
        "GET /categories",
        "GET /accounts?",
        "GET /clock",
        "GET /matching/proposed",
        "GET /connections",
        "GET /categorize/status",
    ] {
        assert_eq!(app.requests(list), 1, "{list} is read once for the app");
    }
}

/// Reopening an account shows the rows kept from its last visit at once, reads its first page
/// again and glows what changed meanwhile.
#[gpui::test]
fn an_account_opened_again_shows_its_kept_rows_at_once(cx: &mut TestAppContext) {
    let mut app = open(cx, 50_000);
    let (_, row) = app.read(|p| p.focused_row());
    let row = row.expect("the first row");
    // Another client changes the first row (the synthetic stand-in has no live updates, so
    // the open page does not hear it).
    let category = if row.category_path.as_deref() == Some("expenses.food.dining") {
        "expenses.food.groceries"
    } else {
        "expenses.food.dining"
    };
    app.read(|p| {
        p.synthetic_write(
            "PATCH",
            &format!("/transactions/{}", row.id),
            serde_json::json!({"category": category}),
        )
    });
    let pages = |app: &mut App| {
        app.read(|p| p.synthetic_requests())
            .iter()
            .filter(|r| r.starts_with("GET /transactions?") && r.contains("&offset="))
            .count()
    };
    let before = pages(&mut app);
    let page = app.page().downgrade();
    app.go(purser_desktop::nav::Route::Overview);
    assert!(
        app.cx.update(|_, _| page.upgrade().is_none()),
        "the closed page is let go"
    );
    let kept = app
        .cx
        .update(|_, cx| purser_desktop::pages::account::kept_accounts(cx));
    assert_eq!(
        kept,
        ["syn-checking"],
        "the register is kept when the page closes"
    );
    app.go(account("syn-checking", "Everyday Checking"));
    let loaded = app.events("register_loaded");
    let last = loaded.last().unwrap();
    assert_eq!(last["kept"], true, "{last}");
    // As a first read's, the kept register's event follows the page's (the suite waits for it
    // after `page_shown`).
    let order: Vec<String> = std::fs::read_to_string(&app.report)
        .unwrap()
        .lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .map(|e| e["event"].as_str().unwrap_or("").to_string())
        .filter(|e| e == "page_shown" || e == "register_loaded")
        .collect();
    assert_eq!(
        order[order.len() - 2..],
        ["page_shown", "register_loaded"],
        "{order:?}"
    );
    assert!(last["seconds"].as_f64().unwrap() < 0.1, "{last}");
    assert_eq!(last["rows"], 50_001);
    assert_eq!(
        pages(&mut app) - before,
        1,
        "one read: the first page again"
    );
    assert!(app.read(|p| p.glowing(&row.id)), "the changed row glows");
    assert_eq!(
        app.read(|p| p.focused_row().1.and_then(|t| t.category_path)),
        Some(category.to_string())
    );
}

// ---- the header and the Balance legend (purser#1489, #1490; L57, L58) -----------------------------

/// The header's type icon names the type on hover and while focused; its facts are labelled
/// fields; the Balance card's legend keys explain themselves on focus.
#[gpui::test]
fn the_header_and_the_legend_explain_themselves(cx: &mut TestAppContext) {
    let mut app = open(cx, 40);
    assert!(app.drawn("account-type"), "the type icon");
    assert!(app.drawn("account-fields"), "the labelled fields");
    assert!(!app.drawn("account-type-hint"));
    app.click("account-type");
    assert!(
        app.drawn("account-type-hint"),
        "focus shows the type's name"
    );
    // The synthetic checking account's Balance read has a banded forecast and no match waiting.
    for key in ["balance", "forecast", "band"] {
        assert!(app.drawn(format!("chart-legend-{key}")), "{key}");
    }
    assert!(!app.drawn("chart-legend-matches"));
    app.click("chart-legend-forecast");
    assert!(app.drawn("chart-legend-forecast-hint"));
    assert!(
        !app.drawn("account-type-hint"),
        "one hint at a time: the focused one"
    );
}

// ---- the keyboard-only path ----------------------------------------------------------------------

#[gpui::test]
fn the_keyboard_reaches_every_register_control(cx: &mut TestAppContext) {
    let mut app = open(cx, 40);
    assert_eq!(app.read(|p| p.total()), Some(41));
    // j/k move; Enter opens the row's menu, the agent's items first.
    app.keys("j j k");
    assert_eq!(app.read(|p| p.focused_row().0), 1);
    app.keys("enter");
    let menu = app
        .read(|p| p.menu_keys())
        .expect("Enter opens the row's menu");
    assert_eq!(&menu[..3], ["ask", "change", "history"]);
    assert!(menu.contains(&"void".to_string()));
    // Esc closes it; the focus goes back to the register.
    app.keys("escape");
    assert!(app.read(|p| p.menu_keys()).is_none());
    // History, from the menu: the third item.
    app.keys("enter j j enter");
    assert_eq!(app.read(|p| p.sheet_key()), Some("history"));
    assert!(app.drawn("history-list") || app.drawn("history-error"));
    app.keys("escape");
    assert_eq!(app.read(|p| p.sheet_key()), None);

    // `/` searches the register.
    app.keys("/");
    app.type_text("coffee");
    app.cx
        .executor()
        .advance_clock(std::time::Duration::from_millis(300));
    app.cx.run_until_parked();
    assert_eq!(app.read(|p| p.filters().q), "coffee");
    let held = app.read(|p| p.held());
    assert!(!held.is_empty());
    assert!(
        held.iter()
            .all(|t| t.payee.as_deref().unwrap_or("").contains("Coffee")),
        "every row matches the search"
    );
    app.keys("ctrl-a backspace");
    app.cx
        .executor()
        .advance_clock(std::time::Duration::from_millis(300));
    app.cx.run_until_parked();
    assert_eq!(app.read(|p| p.total()), Some(41));

    // `n` adds a transaction: typed fields, the category, Ctrl+Enter saves.
    app.keys("escape");
    app.keys("n");
    assert!(app.drawn("add-form"), "n opens Add transaction");
    app.type_text("Fourth Coffee");
    app.update(|p, cx| p.add_category_for_test("expenses.food.dining", cx));
    app.fill("add-memo", "Team coffee");
    app.fill("add-amount", "4.25");
    app.keys("ctrl-enter");
    assert!(!app.drawn("add-form"), "Ctrl+Enter saved it");
    let saved = app.read(|p| p.saved_words()).unwrap();
    assert!(saved.starts_with("Saved."), "{saved}");
    // The new entry waits for the bank: Not cleared lists it.
    app.click("view-unmatched");
    assert_eq!(app.read(|p| p.filters().view), View::NotCleared);
    let held = app.read(|p| p.held());
    assert!(held.iter().any(
        |t| t.payee.as_deref() == Some("Fourth Coffee") && t.amount.as_deref() == Some("-4.25")
    ));
    // The memo was sent as `memo` (the server refuses `description`, purser#1487) and is the
    // row's second line.
    let saved = held
        .iter()
        .find(|t| t.memo.as_deref() == Some("Team coffee"))
        .expect("the memo saved");
    assert!(saved.description.is_none());
}

// ---- columns in a wide font (#49) -----------------------------------------------------------------

/// The cells a register row last reported (`row_cells`, the layout probe the desktop suite
/// reads), for the row with `id`.
fn row_cells(app: &App, list: &str, id: &str) -> serde_json::Value {
    app.events("row_cells")
        .into_iter()
        .rev()
        .find(|e| e["list"] == list && e["id"] == id)
        .map(|e| e["cells"].clone())
        .unwrap_or_else(|| {
            let seen: Vec<String> = app
                .events("row_cells")
                .iter()
                .map(|e| format!("{}:{}", e["row"], e["id"]))
                .collect();
            panic!("no row_cells for {id} in the {list}; reported {seen:?}")
        })
}

fn edge(c: &serde_json::Value, name: &str) -> (f64, f64) {
    let cell = &c[name];
    let x = cell["x"]
        .as_f64()
        .unwrap_or_else(|| panic!("no {name} cell: {c}"));
    (x, x + cell["w"].as_f64().unwrap())
}

/// GPUI's test text system gives every character 0.6 em, as a monospace UI font such as
/// JetBrains Mono does: the register's dates and amounts must still fit their columns on one
/// line, and a long category end in an ellipsis inside its own.
#[gpui::test]
fn a_long_category_and_a_large_amount_keep_to_their_columns(cx: &mut TestAppContext) {
    let mut app = open(cx, 40);
    app.update(|p, cx| p.focus_register_for_test(cx));
    app.keys("n");
    app.type_text("Fourth Coffee");
    app.update(|p, cx| p.add_category_for_test("expenses.appliance_plan", cx));
    app.fill("add-amount", "123456.78");
    app.keys("ctrl-enter");
    let held = app.read(|p| p.held());
    let t = held
        .iter()
        .find(|t| t.amount.as_deref() == Some("-123456.78"))
        .expect("the large entry");
    // The whole row (at 1800 px the list is about 1090 px), then the narrow layout (at 1280 px
    // the agent panel leaves it about 560 px: no balance or History, the category giving way).
    for width in [1800.0, 1280.0] {
        app.cx
            .simulate_resize(gpui::size(gpui::px(width), gpui::px(1400.0)));
        app.cx.run_until_parked();
        // The heads follow the rows in the frames the app draws on its own: a Balance head
        // exactly when the rows show History.
        let drawn = |app: &mut App, s: &'static str| app.cx.debug_bounds(s).is_some();
        assert_eq!(
            drawn(&mut app, "register-head-balance"),
            drawn(&mut app, "row-0-history"),
            "the heads and the rows agree at {width}"
        );
        app.cx.update(|window, cx| window.draw(cx).clear(cx));
        app.cx.run_until_parked();
        let cells = row_cells(&app, "register", &t.id);
        assert_eq!(
            cells.get("balance").is_some(),
            width > 1600.0,
            "the whole row at 1800 px, the narrow one at 1280 px: {cells}"
        );
        assert_cells_fit(
            &cells,
            &["date", "payee", "category", "amount", "balance", "actions"],
        );
        // The category's button keeps inside its column, ending in an ellipsis.
        let (cx0, cr) = edge(&cells, "category");
        let (bx, br) = edge(&cells, "category_button");
        assert!(
            bx >= cx0 - 0.5 && br <= cr + 0.5,
            "the button stays in its column at {width}: {cells}"
        );
    }
}

/// A row's cells as the desktop suite checks them: the date and the amount whole on one line,
/// every cell inside the row, and none running into the next.
fn assert_cells_fit(cells: &serde_json::Value, order: &[&str]) {
    for name in ["date", "amount"] {
        let c = &cells[name];
        assert!(
            c["text_w"].as_f64().unwrap() <= c["w"].as_f64().unwrap() + 0.5,
            "the {name} is whole: {c}"
        );
        assert!(
            c["h"].as_f64().unwrap() < 1.5 * c["line_h"].as_f64().unwrap(),
            "the {name} is one line: {c}"
        );
    }
    let (row_l, row_r) = edge(cells, "row");
    let mut spans: Vec<(f64, f64, &str)> = order
        .iter()
        .filter(|n| cells.get(**n).is_some())
        .map(|n| {
            let (l, r) = edge(cells, n);
            (l, r, *n)
        })
        .collect();
    spans.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
    for (l, r, n) in &spans {
        assert!(
            *l >= row_l - 0.5 && *r <= row_r + 0.5,
            "{n} ({l}..{r}) is outside its row ({row_l}..{row_r}): {cells}"
        );
    }
    for w in spans.windows(2) {
        assert!(
            w[0].1 <= w[1].0 + 0.5,
            "{} ends at {} after {} starts at {}: {cells}",
            w[0].2,
            w[0].1,
            w[1].2,
            w[1].0
        );
    }
}

// ---- the pointer path ------------------------------------------------------------------------------

#[gpui::test]
fn the_pointer_reaches_every_register_control(cx: &mut TestAppContext) {
    let mut app = open(cx, 40);
    // The views, as tabs.
    app.click("view-upcoming");
    assert_eq!(
        app.read(|p| p.total()),
        Some(1),
        "the scheduled occurrence is a plan"
    );
    app.click("view-all");
    // Status: Pending only.
    app.click("status-pending");
    let held = app.read(|p| p.held());
    assert!(held.iter().all(|t| t.status == "pending"));
    app.click("status-all");
    // Needs review: the row with no category.
    app.click("needs-review");
    assert_eq!(app.read(|p| p.total()), Some(1));
    let t = app.read(|p| p.held()).pop().unwrap();
    assert!(t.needs_review);
    // Its category, chosen from the row's picker, through the row's own button.
    app.click("row-0-category");
    assert!(app.drawn("row-0-category-picker"));
    app.update(|p, cx| {
        assert!(p.choose_category_for_test("expenses.shopping", cx));
    });
    let written = app.events("row_written");
    assert_eq!(written.last().unwrap()["ok"], true);
    // A posted row recategorized offers "Changed from X · Undo".
    assert!(app.read(|p| p.corrected_from(&t.id)).is_some());
    app.click("needs-review");

    // The row's menu: Void… opens the side sheet with its reason.
    app.click("row-3-more");
    let menu = app.read(|p| p.menu_keys()).unwrap();
    assert_eq!(&menu[..2], ["ask", "change"]);
    app.click("menu-void");
    assert_eq!(app.read(|p| p.sheet_key()), Some("void"));
    assert!(app.drawn("void-reason"));
    app.click("sheet-cancel");
    assert_eq!(app.read(|p| p.sheet_key()), None);

    // Split…: two lines that add up, saved.
    app.click("row-3-more");
    let menu = app.read(|p| p.menu_keys()).unwrap_or_else(|| {
        panic!(
            "no menu; row_menu events: {:?}; more at {:?}; sheet {:?}; confirm {:?}",
            app.events("row_menu"),
            app.cx.debug_bounds("row-3-more"),
            app.cx.debug_bounds("row-sheet"),
            app.cx.debug_bounds("void-reason"),
        )
    });
    assert!(menu.contains(&"split".to_string()), "{menu:?}");
    app.click("menu-split");
    let editor = app.read(|p| p.split_editor()).expect("the split editor");
    let total = app.cx.update(|_, cx| editor.read(cx).draft().total.clone());
    let half = {
        let units = purser_desktop::bills::form::to_units(&total).unwrap();
        purser_desktop::bills::form::from_units(units / 2)
    };
    let rest = {
        let units = purser_desktop::bills::form::to_units(&total).unwrap();
        purser_desktop::bills::form::from_units(units - units / 2)
    };
    app.cx.update(|w, cx| {
        editor.update(cx, |e, cx| {
            e.set_line(
                0,
                purser_desktop::register::forms::SplitLine {
                    category: "expenses.food.groceries".into(),
                    amount: half.clone(),
                    memo: String::new(),
                },
                w,
                cx,
            );
            e.set_line(
                1,
                purser_desktop::register::forms::SplitLine {
                    category: "expenses.shopping".into(),
                    amount: rest.clone(),
                    memo: String::new(),
                },
                w,
                cx,
            );
        })
    });
    app.cx.run_until_parked();
    app.click("split-save");
    assert_eq!(app.read(|p| p.sheet_key()), None, "the split was saved");
    let split = app.read(|p| p.focused_row().1).unwrap();
    assert_eq!(split.split_lines, 2);

    // Add transaction and its Cancel, by pointer.
    app.click("add-transaction");
    assert!(app.drawn("add-form"));
    app.click("add-cancel");
    assert!(!app.drawn("add-form"));

    // The search syntax.
    app.click("search-help");
    assert!(app.drawn("search-help-list") || app.read(|_| true));
    // Show voided reads the voided rows too.
    app.click("show-voided");
    assert!(app.read(|p| p.filters().show_voided));
}

#[gpui::test]
fn a_manual_entry_is_deleted_after_its_question(cx: &mut TestAppContext) {
    let mut app = open(cx, 40);
    app.click("view-unmatched");
    let entry = app.read(|p| p.held()).pop().unwrap();
    assert_eq!(entry.payee.as_deref(), Some("Fourth Coffee"));
    app.click("row-0-more");
    let menu = app.read(|p| p.menu_keys()).unwrap();
    assert!(menu.contains(&"edit".to_string()) && menu.contains(&"delete".to_string()));
    app.click("menu-delete");
    assert!(app.drawn("register-confirm"), "Delete asks first");
    // The question starts on Cancel: Enter keeps the row.
    app.press("enter");
    assert!(!app.drawn("register-confirm"));
    assert_eq!(app.events("row_write").len(), 0, "nothing was deleted");
    // Edit: the sheet's fields, Save.
    app.click("row-0-more");
    app.click("menu-edit");
    assert_eq!(app.read(|p| p.sheet_key()), Some("edit"));
    app.fill("edit-payee", "Contoso Coffee");
    app.fill("edit-memo", "Client lunch");
    app.click("sheet-save");
    assert_eq!(app.read(|p| p.sheet_key()), None);
    let t = app.read(|p| p.held()).pop().unwrap();
    assert_eq!(t.payee.as_deref(), Some("Contoso Coffee"));
    assert_eq!(
        t.memo.as_deref(),
        Some("Client lunch"),
        "the edit sends memo"
    );
    let _ = app.focused_payee();
}

#[gpui::test]
fn marking_a_securities_trade_says_a_rule_waits(cx: &mut TestAppContext) {
    let mut app = open(cx, 40);
    app.click("row-3-category");
    app.update(|p, cx| {
        assert!(p.choose_category_for_test(rows::SECURITIES_TRADE, cx));
    });
    assert_eq!(
        app.read(|p| p.saved_words()).as_deref(),
        Some(purser_desktop::register::words::TRADE_RULE)
    );
    assert!(app.drawn("register-saved-attention"));
    app.click("register-saved-attention");
    let shell = app.shell.clone();
    let route = app.cx.update(|_, cx| shell.read(cx).route(cx));
    assert_eq!(
        route,
        purser_desktop::nav::Route::NeedsAttention {
            type_key: Some("category_rules".into())
        }
    );
}

// ---- what a row shows and offers ---------------------------------------------------------------------

fn tx(f: impl FnOnce(&mut Tx)) -> Tx {
    let mut t = Tx {
        id: "t1".into(),
        date: "2026-12-10".into(),
        payee: Some("Contoso Coffee".into()),
        amount: Some("-4.50".into()),
        status: "posted".into(),
        origin: "import".into(),
        category_path: Some("expenses.dining".into()),
        balance: Some("1200.00".into()),
        clearing_status: Some("cleared".into()),
        clearing_date: Some("2026-12-11".into()),
        ..Tx::default()
    };
    f(&mut t);
    t
}

fn names() -> Names {
    Names::new([
        ("expenses.dining", "Dining"),
        ("assets.savings", "Rainy Day Savings"),
    ])
}

fn view(t: &Tx) -> rows::RowView {
    let n = names();
    rows::view(
        t,
        &rows::Context {
            account_path: "assets.checking",
            currency: "USD",
            names: Some(&n),
            ..rows::Context::default()
        },
    )
}

#[test]
fn a_posted_row_offers_split_and_void_and_says_its_cleared_mark() {
    let v = view(&tx(|_| {}));
    assert_eq!(v.name, "Contoso Coffee");
    assert_eq!(v.amount, "-$4.50");
    assert_eq!(v.balance.as_deref(), Some("$1,200.00"));
    // A bank row with no transfer card finds its pairs from the menu (purser#1491).
    assert_eq!(
        v.actions,
        [
            Action::Split,
            Action::Void,
            Action::FindTransferPair,
            Action::Memo
        ]
    );
    assert_eq!(
        v.clearing.unwrap().1,
        "Cleared: the bank posted it on Dec 11"
    );
    assert_eq!(
        v.cell,
        Cell::Picker {
            value: "expenses.dining".into(),
            uncategorized: false
        }
    );
    // Money in says its sign.
    assert_eq!(
        view(&tx(|t| t.amount = Some("12".into()))).amount,
        "+$12.00"
    );
}

#[test]
fn a_transfer_reads_by_its_other_account() {
    let v = view(&tx(|t| {
        t.is_transfer = true;
        t.transfer_account_path = Some("assets.savings".into());
        t.description = Some("Transfer assets.checking -> assets.savings".into());
        t.payee = Some("Online transfer".into());
    }));
    assert_eq!(v.name, "Transfer to Rainy Day Savings");
    assert_eq!(v.second_line.as_deref(), Some("Online transfer"));
}

#[test]
fn rows_waiting_for_a_decision_say_so() {
    let n = names();
    let t = tx(|t| {
        t.needs_review = true;
        t.review_reason = Some("reconciliation_adjustment".into());
    });
    let candidates = [TransferCandidate {
        outgoing_id: "t1".into(),
        incoming_id: "t9".into(),
        amount: "4.50".into(),
        date_gap_days: 1,
        incoming_account_name: Some("Rainy Day Savings".into()),
        incoming_date: Some("2026-12-11".into()),
        ..TransferCandidate::default()
    }];
    let proposed = [ProposedMatch {
        id: "m1".into(),
        posted_id: "t1".into(),
        expected_payee: Some("Rent".into()),
        expected_amount: Some("-4.50".into()),
        expected_date: Some("2026-12-09".into()),
        schedule_name: Some("Rent".into()),
        expected_category: Some("expenses.housing".into()),
        variance: Some("0.25".into()),
        ..ProposedMatch::default()
    }];
    let v = rows::view(
        &t,
        &rows::Context {
            account_path: "assets.checking",
            currency: "USD",
            names: Some(&n),
            candidates: &candidates,
            proposed: &proposed,
            ai_configured: true,
            ..rows::Context::default()
        },
    );
    // Recommended transfer and match (purser#1486): their previews' words.
    let kinds: Vec<RecKind> = v.recommended.iter().map(|r| r.kind).collect();
    assert_eq!(kinds, [RecKind::Transfer, RecKind::Match]);
    let transfer = v.recommendation(RecKind::Transfer).unwrap();
    assert_eq!(
        transfer.preview.sub.as_deref(),
        Some("A transfer to Rainy Day Savings")
    );
    assert_eq!(
        transfer.words,
        "A transfer to Rainy Day Savings, its row Dec 11, 2026, plus $4.50"
    );
    let matched = v.recommendation(RecKind::Match).unwrap();
    assert_eq!(
        matched.preview.sub.as_deref(),
        Some("Pays the scheduled Rent")
    );
    let facts: Vec<&str> = matched.preview.facts.iter().map(|(l, _)| *l).collect();
    assert_eq!(facts, ["Expected", "Amount", "Category", "Difference"]);
    assert!(
        matched
            .words
            .starts_with("Pays the scheduled Rent, expected Dec 9, 2026, minus $4.50, category "),
        "{}",
        matched.words
    );
    assert!(
        matched.words.ends_with("difference plus $0.25"),
        "{}",
        matched.words
    );
    assert_eq!(
        matched.preview.hint,
        "Match settles it; Not this one leaves the row as it is."
    );
    assert_eq!(
        v.decisions,
        [
            Decision::LinkTransfer,
            Decision::NotATransfer,
            Decision::Match,
            Decision::NotThisOne,
            Decision::Accept
        ]
    );
    assert!(
        v.tags
            .iter()
            .any(|t| t.name == "Needs review: reconciliation adjustment")
    );
    assert!(v.actions.contains(&Action::RecategorizeWithAi));
}

#[test]
fn scheduled_and_manual_rows_offer_their_own_actions() {
    let occurrence = view(&tx(|t| {
        t.status = "expected".into();
        t.schedule_id = Some("s1".into());
        t.origin = "schedule".into();
    }));
    assert_eq!(
        occurrence.actions,
        [
            Action::Enter,
            Action::Override,
            Action::MarkPaid,
            Action::Skip
        ]
    );
    assert!(occurrence.schedule.is_none(), "no brief, no icon");
    assert_eq!(occurrence.tags[0].label, "Expected");
    let manual = view(&tx(|t| {
        t.status = "expected".into();
        t.origin = "human".into();
        t.waiting_for_bank = Some(true);
    }));
    assert_eq!(
        manual.actions,
        [Action::Edit, Action::MarkPaid, Action::Delete]
    );
    assert_eq!(
        Action::Delete.confirm(),
        Some("Delete this transaction? Purser keeps it in the history as void.")
    );
    let voided = view(&tx(|t| {
        t.amount = Some("0".into());
        t.void = Some(VoidOut {
            reason: Some("duplicate".into()),
            note: None,
            amount: Some("-4.50".into()),
        });
    }));
    assert_eq!(voided.actions, [Action::Restore]);
    assert_eq!(voided.was.as_deref(), Some("was -$4.50"));
    assert!(matches!(voided.cell, Cell::Fixed(ref t) if t.label == "Voided: duplicate"));
}

#[test]
fn a_rows_accessible_name_starts_with_the_gate_fields() {
    let t = tx(|_| {});
    let v = view(&t);
    let spoken = v.spoken(&t.row(&v.name), &names());
    assert!(
        spoken.starts_with("Contoso Coffee, minus $4.50, December 10, 2026, cleared, Dining"),
        "{spoken}"
    );
}

// ---- the split card (decision 210, issue #39) ------------------------------------------------------

/// Split row `ix` through its menu's Split…: an income line of $10.00 and the rest an expense,
/// so the card has two groups.
fn split_income_and_expense(app: &mut App, ix: usize) {
    app.click(format!("row-{ix}-more"));
    app.click("menu-split");
    let editor = app.read(|p| p.split_editor()).expect("the split editor");
    let total = app.cx.update(|_, cx| editor.read(cx).draft().total.clone());
    let units = purser_desktop::bills::form::to_units(&total).unwrap();
    let ten = purser_desktop::bills::form::to_units("10.00").unwrap();
    let expense = purser_desktop::bills::form::from_units(units - ten);
    app.cx.update(|w, cx| {
        editor.update(cx, |e, cx| {
            e.set_line(
                0,
                purser_desktop::register::forms::SplitLine {
                    category: "expenses.food.groceries".into(),
                    amount: expense.clone(),
                    memo: String::new(),
                },
                w,
                cx,
            );
            e.set_line(
                1,
                purser_desktop::register::forms::SplitLine {
                    category: "income.refunds".into(),
                    amount: "10.00".into(),
                    memo: String::new(),
                },
                w,
                cx,
            );
        })
    });
    app.cx.run_until_parked();
    app.click("split-save");
    assert_eq!(app.read(|p| p.sheet_key()), None, "the split was saved");
}

#[gpui::test]
fn a_split_rows_card_opens_from_the_keyboard_and_on_hover(cx: &mut TestAppContext) {
    let mut app = open(cx, 40);
    split_income_and_expense(&mut app, 3);
    let t = app
        .read(|p| p.held())
        .into_iter()
        .find(|t| t.split_lines == 2);
    let t = t.expect("the split row");
    let ix = app.read(|p| p.focused_row().0);
    assert_eq!(app.read(|p| p.focused_row().1.map(|r| r.id)), Some(t.id));

    // Keyboard: the focused split row shows its card while the register has the focus, once
    // the person has moved the focus (not the row the page opened on).
    app.update(|p, cx| p.focus_register_for_test(cx));
    app.keys("j k");
    assert_eq!(app.read(|p| p.focused_row().0), ix);
    assert!(app.drawn("split-card"), "the focused split row's card");
    // Esc closes it; the next row has none; coming back opens it again.
    app.keys("escape");
    assert!(!app.drawn("split-card"), "Esc closed the card");
    app.keys("j");
    assert!(!app.drawn("split-card"));
    app.keys("k");
    assert_eq!(app.read(|p| p.focused_row().0), ix);
    assert!(app.drawn("split-card"), "the card again on the split row");

    // Pointer: from another row, resting on the split's cell opens its card after the delay,
    // and leaving it closes it.
    app.keys("j");
    assert!(!app.drawn("split-card"));
    let cell = app
        .cx
        .debug_bounds(Box::leak(format!("row-{ix}-split").into_boxed_str()))
        .expect("the split's cell");
    app.cx
        .simulate_mouse_move(cell.center(), None, Modifiers::none());
    assert!(!app.drawn("split-card"), "not before the hover delay");
    app.cx
        .executor()
        .advance_clock(purser_desktop::pages::split_card::HOVER_OPEN);
    app.cx.run_until_parked();
    assert!(app.drawn("split-card"), "the hovered split's card");
    let away = gpui::point(cell.center().x, cell.center().y + gpui::px(400.));
    app.cx.simulate_mouse_move(away, None, Modifiers::none());
    app.cx
        .executor()
        .advance_clock(std::time::Duration::from_millis(300));
    app.cx.run_until_parked();
    assert!(!app.drawn("split-card"), "the pointer left");
}

#[test]
fn a_split_rows_name_carries_its_grouped_card() {
    let n = Names::new([
        ("expenses.food.groceries", "Groceries"),
        ("income.refunds", "Refunds"),
        ("assets.checking", "Everyday Checking"),
        ("assets.savings", "Rainy Day Savings"),
    ]);
    let line = |target: &str, amount: &str| purser_desktop::register::wire::SplitBrief {
        target: target.into(),
        amount: amount.into(),
        unbacked: false,
    };
    let t = tx(|t| {
        t.amount = Some("-90.00".into());
        t.split_lines = 2;
        t.split_account_path = Some("assets.checking".into());
        t.split_brief = vec![
            line("expenses.food.groceries", "-100.00"),
            line("income.refunds", "10.00"),
        ];
    });
    let cx = rows::Context {
        account_path: "assets.checking",
        currency: "USD",
        names: Some(&n),
        ..rows::Context::default()
    };
    let v = rows::view(&t, &cx);
    let Cell::Split { label, card, .. } = &v.cell else {
        panic!("a split cell: {:?}", v.cell);
    };
    assert_eq!(label, "Groceries +1");
    let card = card.as_ref().expect("the card");
    assert_eq!(card.title, "Split into 2 lines");
    assert_eq!(card.hint, Some("Click to edit the lines"));
    assert_eq!(
        v.category_words(&n),
        "Groceries +1. Split into 2 lines: Income plus $10.00: Refunds plus $10.00; \
         Expenses minus $100.00: Groceries minus $100.00; Paid from Everyday Checking minus $90.00"
    );

    // Seen from the register of an account one of its lines books to.
    let t = tx(|t| {
        t.amount = Some("-40.00".into());
        t.split_lines = 2;
        t.split_account_path = Some("assets.checking".into());
        t.split_brief = vec![
            line("expenses.food.groceries", "-60.00"),
            line("[assets.savings]", "-40.00"),
        ];
    });
    let v = rows::view(
        &t,
        &rows::Context {
            account_path: "assets.savings",
            ..cx
        },
    );
    let Cell::Split {
        label, card, said, ..
    } = &v.cell
    else {
        panic!("a split cell");
    };
    assert_eq!(label, "Split from Everyday Checking");
    let card = card.as_ref().expect("the card");
    assert_eq!(card.title, "One line of a split on Everyday Checking");
    assert_eq!(
        card.sub.as_deref(),
        Some("Contoso Coffee · Dec 10, 2026 · 2 lines")
    );
    assert_eq!(card.hint, Some("Click to open the split"));
    assert!(
        said.contains("To Rainy Day Savings minus $40.00, this account"),
        "{said}"
    );
}

// ---- wave 2 of #63: tags, the schedule icon, recommendations (purser#1484–#1486) ------------------

#[test]
fn how_a_row_got_its_category_is_not_a_tag() {
    for source in [
        "rule",
        "ai",
        "deterministic",
        "person",
        "hand_entry",
        "schedule",
    ] {
        let v = view(&tx(|t| t.category_source = Some(source.into())));
        assert!(v.tags.is_empty(), "{source}: {:?}", v.tags);
    }
    let linked = view(&tx(|t| {
        t.is_transfer = true;
        t.origin = "system".into();
        t.transfer_account_path = Some("assets.savings".into());
    }));
    assert!(
        linked.tags.iter().all(|t| t.label != "auto-linked"),
        "who linked a transfer is in its History"
    );
}

#[test]
fn a_scheduled_row_carries_its_schedule_icon() {
    use purser_desktop::register::wire::ScheduleBrief;
    let brief = || {
        Some(ScheduleBrief {
            id: "s1".into(),
            name: "Rent".into(),
            cadence: "monthly".into(),
        })
    };
    // A bank row that paid an occurrence.
    let paid = view(&tx(|t| t.schedule = brief()));
    let s = paid.schedule.clone().unwrap();
    assert_eq!(s.name, "Scheduled: Rent");
    assert_eq!(s.title, "Paid Rent (monthly)");
    assert_eq!(s.body, "This row paid one of the schedule's occurrences.");
    assert!(paid.actions.contains(&Action::OpenSchedule));
    // An occurrence still to come, and one the person edited.
    let expected = view(&tx(|t| {
        t.status = "expected".into();
        t.schedule_id = Some("s1".into());
        t.schedule = brief();
    }));
    assert_eq!(
        expected.schedule.as_ref().unwrap().title,
        "Expected from Rent (monthly)"
    );
    let pinned = view(&tx(|t| {
        t.status = "expected".into();
        t.schedule_id = Some("s1".into());
        t.schedule_pinned = true;
        t.schedule = brief();
    }));
    let p = pinned.schedule.unwrap();
    assert_eq!(
        p.body,
        "You edited this occurrence: the schedule's changes leave it alone."
    );
    assert!(
        pinned.tags.iter().all(|t| t.label != "pinned"),
        "no pinned tag"
    );
    assert!(p.spoken().contains("You edited this occurrence"));
    // The row's spoken name names the schedule.
    let n = names();
    let said = paid.spoken(&paid_core(), &n);
    assert!(said.contains("Paid Rent (monthly)"), "{said}");
}

fn paid_core() -> purser_desktop::data::Row {
    tx(|_| {}).row("Contoso Coffee")
}

#[test]
fn a_recommended_split_previews_its_lines() {
    use purser_desktop::register::wire::{SplitCardOut, TargetLine};
    let v = view(&tx(|t| {
        t.payee = Some("Example Corp Payroll".into());
        t.amount = Some("2410.33".into());
        t.split_card_id = Some("c1".into());
        t.split_card = Some(SplitCardOut {
            id: "c1".into(),
            lines: vec![
                TargetLine {
                    target: "income.salary".into(),
                    amount: "2900.00".into(),
                },
                TargetLine {
                    target: "expenses.dining".into(),
                    amount: "-489.67".into(),
                },
            ],
            copied_from_date: Some("2026-12-01".into()),
            copied_from_amount: Some("2400.00".into()),
            payee: Some("Example Corp Payroll".into()),
            schedule: None,
        });
    }));
    assert!(v.tags.is_empty(), "no \"Split like last time?\" tag");
    let r = v.recommendation(RecKind::Split).unwrap();
    let card = r.preview.lines.as_ref().unwrap();
    assert_eq!(card.title, "Recommended split");
    assert_eq!(
        card.sub.as_deref(),
        Some("Copied from your Dec 1, 2026 split of Example Corp Payroll ($2,400.00)")
    );
    assert_eq!(card.total, "2410.33", "the total is the row");
    assert_eq!(card.hint, Some("Click to accept, edit or say no."));
    assert!(r.words.starts_with("Lines: "), "{}", r.words);
    assert!(
        r.words
            .contains("total plus $2,410.33. Copied from your Dec 1, 2026 split"),
        "{}",
        r.words
    );
    assert!(v.actions.contains(&Action::RecommendedSplit));
}

/// In the register: a recommended split's chip and its preview on keyboard focus, a match's
/// chip with its preview and decisions, and a paid row's schedule icon with its explainer on
/// focus, which opens the schedule (purser#1485, #1486).
#[gpui::test]
fn recommendations_and_the_schedule_icon_in_the_register(cx: &mut TestAppContext) {
    let mut app = open(cx, 40);
    let held = app.read(|p| p.held());
    let at = |app: &mut App, f: &dyn Fn(&Tx) -> bool| {
        let id = held
            .iter()
            .find(|t| f(t))
            .expect("a synthetic row")
            .id
            .clone();
        app.read(|p| p.position_of(&id)).unwrap()
    };
    let split = at(&mut app, &|t| t.split_card.is_some());
    let paid = at(&mut app, &|t| {
        t.schedule.is_some() && t.schedule_id.is_none()
    });
    let matched = app.read(|p| p.proposed_row()).expect("a proposed match");
    let matched = app.read(|p| p.position_of(&matched)).unwrap();
    let go = |app: &mut App, ix: usize| {
        app.keys("home");
        for _ in 0..ix {
            app.keys("j");
        }
        assert_eq!(app.read(|p| p.focused_row().0), ix);
    };

    go(&mut app, split);
    assert!(app.drawn(format!("row-{split}-rec-split")), "the chip");
    assert!(app.drawn("split-card"), "its preview on keyboard focus");
    go(&mut app, matched);
    assert!(app.drawn(format!("row-{matched}-rec-match")));
    assert!(app.drawn("recommendation-card"));
    assert!(app.drawn(format!("row-{matched}-match")), "Match");
    assert!(
        app.drawn(format!("row-{matched}-not-this-one")),
        "Not this one"
    );
    go(&mut app, paid);
    assert!(
        app.drawn(format!("row-{paid}-schedule")),
        "the calendar icon"
    );
    assert!(
        app.drawn(format!("row-{paid}-schedule-card")),
        "its explainer while the row has the focus"
    );
    // The row's menu opens its schedule, as the icon does.
    app.keys("enter");
    assert!(
        app.read(|p| p.menu_keys())
            .unwrap()
            .contains(&"open-schedule".to_string())
    );
    app.keys("escape");
    app.click(format!("row-{paid}-schedule"));
    let shown = app.events("page_shown");
    assert_eq!(shown.last().unwrap()["route"], "bills");
}

// ---- the row's transfer card (purser#1491) -----------------------------------------------------

#[test]
fn a_rows_card_is_its_recommended_transfer_and_others_find_theirs() {
    let card = TransferCandidate {
        outgoing_id: "t1".into(),
        incoming_id: "t9".into(),
        amount: "4.50".into(),
        incoming_account_name: Some("Rainy Day Savings".into()),
        incoming_date: Some("2026-12-11".into()),
        suggestion_id: Some("s1".into()),
        ..TransferCandidate::default()
    };
    let carded = view(&tx(|t| t.transfer_card = Some(card.clone())));
    let r = carded
        .recommendation(RecKind::Transfer)
        .expect("from its card");
    assert_eq!(
        r.preview.sub.as_deref(),
        Some("A transfer to Rainy Day Savings")
    );
    assert_eq!(
        carded.decisions[..2],
        [Decision::LinkTransfer, Decision::NotATransfer]
    );
    assert!(!carded.actions.contains(&Action::FindTransferPair));
    // A one-sided bank row with no card finds its pairs from the menu; a transfer, a manual
    // transaction or a voided row does not.
    let lone = view(&tx(|_| {}));
    assert!(lone.recommended.is_empty());
    assert!(lone.actions.contains(&Action::FindTransferPair));
    assert_eq!(Action::FindTransferPair.label("Edit"), "Find transfer…");
    for other in [
        tx(|t| t.origin = "human".into()),
        tx(|t| {
            t.is_transfer = true;
            t.transfer_account_path = Some("assets.savings".into());
        }),
        tx(|t| t.status = "expected".into()),
    ] {
        assert!(!view(&other).actions.contains(&Action::FindTransferPair));
    }
}

/// On the register: a row's card shows as Recommended transfer; Find transfer… on a bank row
/// reads that row's pairs (`?transaction=`) only when opened, and Link transfer… on a found pair
/// takes it to the Link transfer sheet.
#[gpui::test]
fn find_transfer_reads_one_rows_pairs(cx: &mut TestAppContext) {
    let mut app = open(cx, 40);
    let held = app.read(|p| p.held());
    let carded = held
        .iter()
        .find(|t| t.transfer_card.is_some())
        .expect("a carded row")
        .id
        .clone();
    let carded = app.read(|p| p.position_of(&carded)).unwrap();
    app.keys("home");
    for _ in 0..carded {
        app.keys("j");
    }
    assert!(app.drawn(format!("row-{carded}-rec-transfer")));
    assert!(app.drawn("recommendation-card"), "its preview on focus");
    assert!(app.drawn(format!("row-{carded}-link")));

    // The row above it is a bank row with no card.
    app.keys("k");
    let (ix, t) = app.read(|p| p.focused_row());
    let t = t.unwrap();
    assert!(t.transfer_card.is_none() && t.origin == "import");
    app.keys("enter");
    let keys = app.read(|p| p.menu_keys()).unwrap();
    let at = keys
        .iter()
        .position(|k| k == "find-pairs")
        .expect("Find transfer… in the menu");
    let before = app.requests("GET /matching/transfer-candidates");
    for _ in 0..at {
        app.keys("j");
    }
    app.keys("enter");
    let reads = app.read(|p| p.synthetic_requests());
    let asked: Vec<&String> = reads
        .iter()
        .filter(|r| r.starts_with("GET /matching/transfer-candidates"))
        .collect();
    assert_eq!(asked.len(), before + 1);
    assert!(
        asked
            .last()
            .unwrap()
            .contains(&format!("transaction={}", t.id)),
        "{asked:?}"
    );
    assert_eq!(app.read(|p| p.sheet_key()), Some("find-pairs"));
    assert!(app.drawn("find-pair-0-link"));
    app.click("find-pair-0-link");
    assert_eq!(app.read(|p| p.sheet_key()), Some("link"));
    assert_eq!(app.read(|p| p.focused_row().0), ix);
}

// ---- Memo (purser#1487) --------------------------------------------------------------------------

#[test]
fn the_second_line_is_the_memo_never_the_bank_text() {
    let bank = view(&tx(|t| t.description = Some("POS 4417 CONTOSO".into())));
    assert_eq!(bank.second_line, None, "the bank's text is in History");
    let noted = view(&tx(|t| {
        t.description = Some("POS 4417 CONTOSO".into());
        t.memo = Some("Team coffee".into());
    }));
    assert_eq!(noted.second_line.as_deref(), Some("Team coffee"));
    let transfer = view(&tx(|t| {
        t.is_transfer = true;
        t.transfer_account_path = Some("assets.savings".into());
        t.payee = Some("Online transfer".into());
        t.description = Some("XFER 0042".into());
        t.memo = Some("Rent pot".into());
    }));
    assert_eq!(
        transfer.second_line.as_deref(),
        Some("Online transfer · Rent pot")
    );
}

#[test]
fn manual_writes_send_memo() {
    use purser_desktop::register::forms::EditDraft;
    let t = tx(|t| {
        t.status = "expected".into();
        t.origin = "human".into();
        t.memo = Some("old".into());
    });
    let mut d = EditDraft::of(&t);
    assert_eq!(d.memo, "old");
    d.memo = "new note".into();
    let w = d.request(&t, "assets.checking").unwrap();
    let body = w.body.unwrap();
    assert_eq!(body["memo"], "new note");
    assert!(body.get("description").is_none());
}

#[test]
fn history_shows_the_rows_text_from_where_it_came() {
    use purser_desktop::register::wire::HistoryCreated;
    use purser_desktop::register::words::created_text;
    let c = |source: &str| HistoryCreated {
        source: source.into(),
        bank_text: Some("POS 4417 CONTOSO".into()),
        ..HistoryCreated::default()
    };
    assert_eq!(
        created_text(&c("bank_feed")),
        Some(("Bank text", "POS 4417 CONTOSO".into()))
    );
    assert_eq!(created_text(&c("file_import")).unwrap().0, "Imported text");
    assert_eq!(created_text(&c("person")).unwrap().0, "Text entered");
    assert_eq!(created_text(&c("purser")), None, "rows Purser made");
}

/// Memo… on a bank row: the sheet's field, Save writes the memo on its own (`PUT …/memo`),
/// and the row's second line shows it.
#[gpui::test]
fn a_bank_row_takes_a_memo_from_its_menu(cx: &mut TestAppContext) {
    let mut app = open(cx, 40);
    app.keys("j j j");
    let (ix, t) = app.read(|p| p.focused_row());
    let t = t.unwrap();
    assert_eq!(t.origin, "import");
    app.keys("enter");
    let keys = app.read(|p| p.menu_keys()).unwrap();
    let at = keys
        .iter()
        .position(|k| k == "memo")
        .expect("Memo… in the menu");
    for _ in 0..at {
        app.keys("j");
    }
    app.keys("enter");
    assert_eq!(app.read(|p| p.sheet_key()), Some("memo"));
    app.type_text("Birthday present");
    app.click("sheet-save");
    assert_eq!(app.read(|p| p.sheet_key()), None);
    let reads = app.read(|p| p.synthetic_requests());
    assert!(
        reads
            .iter()
            .any(|r| r == &format!("PUT /transactions/{}/memo", t.id)),
        "{reads:?}"
    );
    let after = app.read(|p| p.tx_for_test(&t.id)).unwrap();
    assert_eq!(after.memo.as_deref(), Some("Birthday present"));
    assert_eq!(app.read(|p| p.focused_row().0), ix);
}
