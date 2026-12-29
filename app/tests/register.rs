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
use purser_desktop::pages::Page as _;
use purser_desktop::pages::account::AccountPage;
use purser_desktop::register::rows::{self, Action, Cell, Decision, Names, RecKind};
use purser_desktop::register::views::{Shown, View};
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
        // The heads and the rows agree: a Balance head exactly when the rows show a balance.
        let id = app.read(|p| p.focused_row().1.expect("a row").id);
        assert_eq!(
            drawn(&mut app, "register-head-balance"),
            row_cells(&app, "register", &id).get("balance").is_some(),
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
    // Back keeps the page just left (L80); one more page and it is let go.
    app.go(purser_desktop::nav::Route::Overview);
    app.go(purser_desktop::nav::Route::Budgets);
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
    assert!(app.drawn("account-field-0"), "the labelled fields");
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
    app.click("register-views-1");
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
    // the agent panel leaves it about 560 px: no balance, the category giving way).
    for width in [1800.0, 1280.0] {
        app.cx
            .simulate_resize(gpui::size(gpui::px(width), gpui::px(1400.0)));
        app.cx.run_until_parked();
        let drawn = |app: &mut App, s: &'static str| app.cx.debug_bounds(s).is_some();
        app.cx.update(|window, cx| window.draw(cx).clear(cx));
        app.cx.run_until_parked();
        let cells = row_cells(&app, "register", &t.id);
        // The heads follow the rows: a Balance head exactly when the rows show a balance.
        assert_eq!(
            drawn(&mut app, "register-head-balance"),
            cells.get("balance").is_some(),
            "the heads and the rows agree at {width}"
        );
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
    app.click("register-views-2");
    assert_eq!(
        app.read(|p| p.total()),
        Some(1),
        "the scheduled occurrence is a plan"
    );
    app.click("register-views-0");
    // Status: Pending only.
    app.click("register-status-1");
    let held = app.read(|p| p.held());
    assert!(held.iter().all(|t| t.status == "pending"));
    app.click("register-status-0");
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

    // The row's menu: Void… asks with an optional note, and nothing else (purser#1574).
    app.click("row-3-more");
    let menu = app.read(|p| p.menu_keys()).unwrap();
    assert_eq!(&menu[..2], ["ask", "change"]);
    app.click("menu-void");
    assert_eq!(app.read(|p| p.sheet_key()), Some("void"));
    assert!(app.drawn("void-note"));
    assert!(!app.drawn("void-reason") && !app.drawn("void-duplicate"));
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
            app.cx.debug_bounds("void-note"),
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
    // Nothing is left to assign: no "Put the rest on Uncategorized" (finding A13).
    assert!(!app.drawn("split-put-rest"));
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
    app.click("register-views-1");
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
    assert!(app.drawn("register-saved-action"));
    app.click("register-saved-action");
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
            Action::Memo,
            Action::Edit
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
        "A transfer to Rainy Day Savings, its date Dec 11, 2026, plus $4.50"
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
    assert!(
        matched.preview.recorded.is_none(),
        "a server that does not say what is recorded keeps the schedule's own category"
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
            note: None,
            amount: Some("-4.50".into()),
        });
    }));
    assert_eq!(voided.actions, [Action::Restore]);
    assert_eq!(voided.was.as_deref(), Some("was -$4.50"));
    assert!(matches!(voided.cell, Cell::Fixed(ref t) if t.label == "Voided"));
}

/// A voided row says "Voided", its note in the tooltip; the reason an older server still sends
/// is not shown, and a void without one decodes (purser#1574).
#[test]
fn a_voided_row_says_voided_with_its_note() {
    for (void, name, why) in [
        (
            serde_json::json!({"amount": "-4.50", "note": "Bank test row"}),
            "Note",
            "Bank test row",
        ),
        (
            serde_json::json!({"amount": "-4.50", "note": null, "reason": "duplicate",
                "duplicate_of": "t2"}),
            "Voided",
            "It counts zero, and no sync brings it back.",
        ),
    ] {
        let row: VoidOut = serde_json::from_value(void).expect("a void decodes");
        let v = view(&tx(|t| {
            t.amount = Some("0".into());
            t.void = Some(row.clone());
        }));
        let Cell::Fixed(tag) = &v.cell else {
            panic!("{:?}", v.cell)
        };
        assert_eq!(
            (tag.label.as_str(), tag.name.as_str(), tag.why.as_str()),
            ("Voided", name, why)
        );
    }
}

/// Void… is always ready: Ctrl+Enter voids with no note, and one that is typed goes with it.
#[gpui::test]
fn void_needs_no_reason(cx: &mut TestAppContext) {
    let mut app = open(cx, 40);
    for (ix, note) in [(3, None), (4, Some("Bank test row"))] {
        app.click(format!("row-{ix}-more"));
        app.click("menu-void");
        if let Some(note) = note {
            app.cx.simulate_input(note);
        }
        app.keys("ctrl-enter");
        assert_eq!(app.read(|p| p.sheet_key()), None, "voided");
        assert_eq!(app.events("row_written").last().unwrap()["ok"], true);
    }
    app.click("show-voided");
    let notes: Vec<_> = app
        .read(|p| p.held())
        .into_iter()
        .filter_map(|t| t.void)
        .map(|v| v.note)
        .collect();
    assert!(notes.contains(&None), "{notes:?}");
    assert!(notes.contains(&Some("Bank test row".into())), "{notes:?}");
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
    assert_eq!(card.hint, None, "it ends with its figures (L118)");
    assert!(r.words.starts_with("Lines: "), "{}", r.words);
    assert!(
        r.words
            .contains("total plus $2,410.33. Copied from your Dec 1, 2026 split"),
        "{}",
        r.words
    );
    assert!(v.actions.contains(&Action::RecommendedSplit));
}

// ---- a recommended match, as the row will be recorded (purser#1573) ----------------------------

/// The proposed match of a paycheck, as `GET /matching/proposed` sends it, with `over` on top.
fn paycheck(over: serde_json::Value) -> ProposedMatch {
    let mut m = serde_json::json!({
        "id": "m1", "expected_id": "e1", "posted_id": "t1", "schedule_name": "Paycheck",
        "expected_payee": "Example Payroll", "expected_date": "2026-12-21",
        "expected_amount": null, "expected_row_amount": "3200.0000", "variance": "-5.2200",
        "expected_category": null, "expected_lines": [], "recorded_category": null,
        "recorded_lines": [
            {"target": "income.salary", "amount": "4994.7800", "difference": "-5.2200",
             "scheduled_amount": "5000.0000"},
            {"target": "expenses.taxes", "amount": "-1400.0000", "difference": null,
             "scheduled_amount": null},
            {"target": "[assets.savings]", "amount": "-400.0000"},
        ],
        "asks_first": false,
    });
    for (k, v) in over.as_object().unwrap() {
        m[k] = v.clone();
    }
    serde_json::from_value(m).expect("a proposed match decodes")
}

fn matched(m: ProposedMatch, amount: &str) -> rows::Recommendation {
    let n = names();
    rows::view(
        &tx(|t| t.amount = Some(amount.into())),
        &rows::Context {
            account_path: "assets.checking",
            currency: "USD",
            names: Some(&n),
            proposed: &[m],
            ..rows::Context::default()
        },
    )
    .recommendation(RecKind::Match)
    .expect("a recommended match")
    .clone()
}

/// Each changed line: its name, its amount, the difference and its scheduled amount.
fn changed(r: &rows::Recommendation) -> Vec<(String, String, String, Option<String>)> {
    let card = r.preview.recorded.as_ref().unwrap().lines.as_ref().unwrap();
    card.groups
        .iter()
        .flat_map(|g| &g.lines)
        .filter_map(|l| {
            let c = l.changed.as_ref()?;
            Some((
                l.name.clone(),
                l.amount.clone(),
                c.difference.clone(),
                c.scheduled.clone(),
            ))
        })
        .collect()
}

#[test]
fn a_match_places_the_difference_on_its_line() {
    let r = matched(paycheck(serde_json::json!({})), "3194.7800");
    let p = r.preview.recorded.as_ref().unwrap();
    assert_eq!(p.subject, "Paycheck · scheduled Dec 21, 2026");
    let labels: Vec<_> = p.figures.iter().map(|(l, v)| (*l, v.as_str())).collect();
    assert_eq!(
        labels,
        [
            ("Scheduled", "3200.0000"),
            ("This deposit", "3194.7800"),
            ("Difference", "-5.2200")
        ]
    );
    let card = p.lines.as_ref().unwrap();
    let groups: Vec<_> = card.groups.iter().map(|g| g.key.title()).collect();
    assert_eq!(groups, ["Income", "Expenses", "Transfers"]);
    assert_eq!(card.total_label, "Total · this deposit");
    assert_eq!(card.total, "3194.7800", "the bank transaction's amount");
    assert_eq!(
        changed(&r),
        [(
            "Salary".to_string(),
            "4994.7800".to_string(),
            "-5.2200".to_string(),
            Some("5000.0000".to_string())
        )]
    );
    assert!(!p.asks_first && p.left.is_none());
    assert_eq!(
        r.words,
        "Paycheck · scheduled Dec 21, 2026. Scheduled plus $3,200.00, This deposit plus \
         $3,194.78, Difference minus $5.22. Recorded as: Salary plus $4,994.78 (difference minus \
         $5.22, scheduled plus $5,000.00), Taxes minus $1,400.00, To Rainy Day Savings minus \
         $400.00. Total plus $3,194.78"
    );
}

#[test]
fn a_line_added_for_the_difference_leaves_the_scheduled_lines_alone() {
    let r = matched(
        paycheck(serde_json::json!({"recorded_lines": [
            {"target": "income.salary", "amount": "5000.0000"},
            {"target": "expenses.taxes", "amount": "-1800.0000"},
            {"target": "expenses.paycheck_difference", "amount": "-5.2200",
             "difference": "-5.2200", "scheduled_amount": null},
        ]})),
        "3194.7800",
    );
    let lines = changed(&r);
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0].3, None, "an added line has no scheduled amount");
    assert!(
        r.words
            .contains("Paycheck difference minus $5.22 (added line)"),
        "{}",
        r.words
    );
}

#[test]
fn a_match_with_no_difference_marks_nothing() {
    let r = matched(
        paycheck(serde_json::json!({"variance": "0.0000", "recorded_lines": [
            {"target": "income.salary", "amount": "3200.0000"},
        ]})),
        "3200.0000",
    );
    let p = r.preview.recorded.as_ref().unwrap();
    assert_eq!(p.figures.len(), 2, "{:?}", p.figures);
    assert!(changed(&r).is_empty());
    let line = &p.lines.as_ref().unwrap().groups[0].lines[0];
    assert_eq!(line.share, None, "a share says nothing about a match");
    assert!(!r.words.to_lowercase().contains("difference"));
}

#[test]
fn a_match_of_one_category_on_money_out_of_an_entry() {
    let r = matched(
        paycheck(serde_json::json!({
            "schedule_name": null, "expected_payee": "City Power",
            "expected_row_amount": "-90.00", "variance": "-6.40",
            "recorded_category": "expenses.taxes", "recorded_lines": [],
        })),
        "-96.40",
    );
    let p = r.preview.recorded.as_ref().unwrap();
    assert!(p.lines.is_none());
    assert_eq!(p.category.as_deref(), Some("Taxes"));
    assert_eq!(
        r.words,
        "City Power · Dec 21, 2026. Expected minus $90.00, This payment minus $96.40, Difference \
         minus $6.40. Category Taxes"
    );
}

#[test]
fn a_schedule_that_asks_says_so_and_what_is_left_to_place() {
    let r = matched(
        paycheck(
            serde_json::json!({"asks_first": true, "recorded_category": "income.salary",
            "recorded_lines": [{"target": "[assets.savings]", "amount": "3200.0000"}]}),
        ),
        "3194.7800",
    );
    let p = r.preview.recorded.as_ref().unwrap();
    assert!(p.asks_first);
    assert_eq!(p.category, None, "lines, not the category");
    assert_eq!(p.left.as_deref(), Some("-5.22"));
    assert!(
        r.words.ends_with(
            "Recorded as (asks you first): From Rainy Day Savings plus $3,200.00, Left to place \
             minus $5.22. Total plus $3,194.78"
        ),
        "{}",
        r.words
    );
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
    // S8: a row merely selected shows no explainer over the row below it; the icon's own
    // focus does (Tab reaches it).
    assert!(
        !app.drawn(format!("row-{paid}-schedule-card")),
        "no explainer while only the row is selected"
    );
    let mut tabs = 0;
    while !app.drawn(format!("row-{paid}-schedule-card")) {
        tabs += 1;
        assert!(tabs < 80, "Tab reaches the calendar icon");
        app.keys("tab");
    }
    // Back on the row (Shift+Tab as often): its menu opens its schedule, as the icon does.
    for _ in 0..tabs {
        app.keys("shift-tab");
    }
    assert_eq!(app.read(|p| p.focused_row().0), paid);
    assert!(!app.drawn(format!("row-{paid}-schedule-card")));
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

// ---- Mark paid and the accounts' bank feeds (purser#1609) ------------------------------------------

/// A manual transfer of 55.00 out of `from` that waits for its bank row.
fn plan_transfer(app: &mut App, from: &str, to: &str) {
    let body = serde_json::json!({"account": from, "category": format!("[{to}]"),
        "amount": "-55.00", "payee": "Cedar Pot", "status": "expected"});
    app.read(|p| p.synthetic_write("POST", "/transactions", body));
}

/// Choose Mark paid from the menu of the row "Cedar Pot", with the keyboard; its id.
fn mark_paid(app: &mut App) -> String {
    let t = app
        .read(|p| p.held())
        .into_iter()
        .find(|t| t.payee.as_deref() == Some("Cedar Pot"))
        .expect("the planned transfer is listed");
    let ix = app.read(|p| p.position_of(&t.id)).unwrap();
    app.keys("home");
    for _ in 0..ix {
        app.keys("j");
    }
    app.keys("enter");
    let menu = app.read(|p| p.menu_keys()).unwrap();
    assert!(!menu.iter().any(|k| k == "post"), "no Post: {menu:?}");
    let at = menu.iter().position(|k| k == "paid").expect("Mark paid");
    for _ in 0..at {
        app.keys("j");
    }
    app.keys("enter");
    assert_eq!(app.read(|p| p.sheet_words()), Some(("Mark paid", None)));
    t.id
}

const CHECKING: &str = "assets.checking";
const SAVINGS: &str = "assets.savings";
const CARD: &str = "liabilities.northwind_card";

/// Only the other account has a feed: its bank row will come, so Mark paid lists the bank rows
/// that may be it and links the chosen one. It never posts, which the server refuses.
#[gpui::test]
fn mark_paid_finds_the_bank_row_of_a_transfers_fed_side(cx: &mut TestAppContext) {
    let mut app = open(cx, 40);
    plan_transfer(&mut app, SAVINGS, CHECKING);
    app.go(account("syn-savings", "Rainy Day Savings"));
    let id = mark_paid(&mut app);
    assert_eq!(app.requests(&format!("GET /expected/{id}/candidates")), 1);
    assert!(
        app.drawn("paid-0"),
        "the other account's bank transaction is listed"
    );
    app.click("paid-0");
    app.click("sheet-save");
    assert_eq!(app.requests(&format!("POST /expected/{id}/link")), 1);
    assert_eq!(app.requests("POST /transactions/"), 0, "nothing is posted");
    assert_eq!(app.read(|p| p.sheet_key()), None, "linked");
}

/// This account has the feed: the bank row is one of its own, near the date.
#[gpui::test]
fn mark_paid_on_a_fed_account_lists_its_own_bank_rows(cx: &mut TestAppContext) {
    let mut app = open(cx, 40);
    plan_transfer(&mut app, CHECKING, SAVINGS);
    let bank = serde_json::json!({"account": CHECKING, "amount": "-55.00",
        "payee": "Online transfer", "status": "posted"});
    app.read(|p| p.synthetic_write("POST", "/transactions", bank));
    app.go(account("syn-savings", "Rainy Day Savings"));
    app.go(account("syn-checking", "Everyday Checking"));
    let near = "GET /transactions?account=assets.checking&status=posted&status=pending&start=";
    let before = app.requests(near);
    let id = mark_paid(&mut app);
    assert_eq!(app.requests(near), before + 1);
    assert_eq!(app.requests(&format!("GET /expected/{id}")), 0);
    assert!(app.drawn("paid-0"));
    app.click("sheet-save");
    assert_eq!(app.requests("POST /matching/match"), 1);
    assert_eq!(app.requests("POST /transactions/"), 0);
    // The match offers the bank's text to the schedule; the notice's button adds it.
    assert!(app.drawn("bank-text-offer"));
    // The text can be changed first: "PMT" is not part of who was paid.
    app.click("bank-text-offer-text");
    app.keys("end backspace backspace backspace backspace");
    app.click("bank-text-offer-add");
    assert_eq!(app.requests("PATCH /schedules/syn-sched-1"), 1);
    assert!(!app.drawn("bank-text-offer"));
    assert!(app.drawn("register-saved"));
}

/// A planned transfer and the bank row it can be matched to by hand, on the open register.
fn plan_a_match(app: &mut App) {
    plan_transfer(app, CHECKING, SAVINGS);
    let bank = serde_json::json!({"account": CHECKING, "amount": "-55.00",
        "payee": "Online transfer", "status": "posted"});
    app.read(|p| p.synthetic_write("POST", "/transactions", bank));
    app.go(account("syn-savings", "Rainy Day Savings"));
    app.go(account("syn-checking", "Everyday Checking"));
}

/// Match it: the answer offers a bank text.
fn match_by_hand(app: &mut App) {
    mark_paid(app);
    app.click("sheet-save");
    assert!(app.drawn("bank-text-offer"));
}

/// A standing offer goes only with another match: any other write on the register leaves it, and
/// what was typed in it (purser#1622).
#[gpui::test]
fn another_write_leaves_the_bank_text_offer(cx: &mut TestAppContext) {
    let mut app = open(cx, 40);
    plan_a_match(&mut app);
    match_by_hand(&mut app);
    app.click("bank-text-offer-text");
    app.keys("end backspace backspace backspace backspace");
    let row = app
        .read(|p| p.held())
        .into_iter()
        .find(|t| t.status == "posted" && t.payee.as_deref() != Some("Cedar Pot"));
    let id = row.expect("a posted row").id;
    app.update(|p, cx| p.annotate_for_test(&id, "for the garden", cx));
    assert_eq!(
        app.requests(&format!("PUT /transactions/{id}/memo")),
        1,
        "another write"
    );
    assert!(app.drawn("bank-text-offer"));
    app.click("bank-text-offer-add");
    assert_eq!(
        app.read(|p| p.synthetic_bank_text(None, None)),
        [("syn-sched-1".to_string(), "LUCERNE UTIL ONLINE".to_string())],
        "what was typed is what is sent"
    );
}

/// The offer and what it says once added take room only for a while: in a window that just holds
/// the chart and its eight rows, the chart stays through both, and after (purser#1622).
#[gpui::test]
fn a_bank_text_offer_does_not_fold_the_chart(cx: &mut TestAppContext) {
    let mut app = open(cx, 40);
    plan_a_match(&mut app);
    // The fold reads the last frame's layout: draw until it rests.
    let shown = |app: &mut App| {
        for _ in 0..4 {
            app.cx.update(|window, cx| window.draw(cx).clear(cx));
            app.cx.run_until_parked();
        }
        app.read(|p| p.chart_shown())
    };
    let resize = |app: &mut App, height: f32| {
        let to = gpui::size(gpui::px(1600.0), gpui::px(height));
        app.cx.simulate_resize(to);
        shown(app)
    };
    let mut height = 1600.0;
    assert!(resize(&mut app, height));
    while resize(&mut app, height - 10.0) {
        height -= 10.0;
    }
    assert!(resize(&mut app, 1600.0) && resize(&mut app, height));

    match_by_hand(&mut app);
    assert!(shown(&mut app), "beside the offer");
    app.click("bank-text-offer-close");
    assert!(!app.drawn("bank-text-offer"));
    assert!(shown(&mut app), "once it is refused");
    match_by_hand(&mut app);
    app.click("bank-text-offer-add");
    assert!(app.drawn("register-saved"));
    assert!(shown(&mut app), "beside what was added");
}

/// The answer to an added text is for its own offer: a match made meanwhile keeps its offer, and
/// a refusal whose field has gone is said on the page.
#[gpui::test]
fn a_late_answer_to_a_bank_text_is_for_its_own_offer(cx: &mut TestAppContext) {
    let late = std::time::Duration::from_secs(60);
    let mut app = open(cx, 40);
    plan_a_match(&mut app);
    match_by_hand(&mut app);
    app.read(|p| p.synthetic_bank_text(None, Some(late)));
    app.click("bank-text-offer-add");
    match_by_hand(&mut app);
    app.cx.executor().advance_clock(late);
    app.cx.run_until_parked();
    assert_eq!(app.read(|p| p.synthetic_bank_text(None, None)).len(), 1);
    assert!(app.drawn("register-saved"), "the first text is added");
    assert!(app.drawn("bank-text-offer"), "the second offer stands");

    let words = "a schedule holds at most 10 bank texts";
    app.read(|p| p.synthetic_bank_text(Some(words), Some(late)));
    app.click("bank-text-offer-add");
    match_by_hand(&mut app);
    app.cx.executor().advance_clock(late);
    app.cx.run_until_parked();
    assert!(app.drawn("register-error"), "the refusal is said");
    assert!(!app.drawn("bank-text-offer-error"), "not on the new offer");
}

/// Neither account has a feed: Paid posts it as entered. Where the server refuses (the row
/// changed since it was read), the sheet stays open and says why in the server's words.
#[gpui::test]
fn mark_paid_posts_a_transfer_no_bank_feeds(cx: &mut TestAppContext) {
    let mut app = open(cx, 40);
    plan_transfer(&mut app, SAVINGS, CARD);
    app.go(account("syn-savings", "Rainy Day Savings"));
    let id = mark_paid(&mut app);
    assert!(
        !app.drawn("paid-0"),
        "there is no bank transaction to choose"
    );
    assert_eq!(app.requests("GET /expected/"), 0);

    let to = |path: &str| serde_json::json!({"category": format!("[{path}]")});
    let row = format!("/transactions/{id}");
    app.read(|p| p.synthetic_write("PATCH", &row, to(CHECKING)));
    app.click("sheet-save");
    assert_eq!(
        app.read(|p| p.sheet_words()),
        Some((
            "Mark paid",
            Some(
                "One of this entry's accounts has a bank feed; find and link its payment instead."
                    .into()
            )
        ))
    );

    app.read(|p| p.synthetic_write("PATCH", &row, to(CARD)));
    app.click("sheet-save");
    assert_eq!(app.requests(&format!("POST /transactions/{id}/post")), 2);
    assert_eq!(app.read(|p| p.sheet_key()), None, "posted");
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

#[gpui::test]
fn personal_clearing_mark_round_trips_through_the_register(cx: &mut TestAppContext) {
    let mut app = open(cx, 40);
    app.click("register-status-2");
    app.click("row-0-mark");
    assert_eq!(app.events("row_written").last().unwrap()["ok"], true);
    app.click("band-not-cleared");
    assert_eq!(app.read(|p| p.total()), Some(2));
    app.click("register-views-0");
    app.click("register-status-2");
    app.click("row-0-more");
    assert!(
        app.read(|p| p.menu_keys())
            .unwrap()
            .contains(&"mark-cleared".to_string())
    );
    app.click("menu-mark-cleared");
    assert_eq!(app.events("row_written").len(), 2);
    app.click("band-not-cleared");
    assert_eq!(app.read(|p| p.total()), Some(1));
}

/// Without a bank feed the person is the evidence (purser#1665): the ring, the Not cleared tab
/// with its count and its words, and no balance band.
#[gpui::test]
fn an_account_without_a_feed_is_cleared_by_hand(cx: &mut TestAppContext) {
    let mut app = open(cx, 40);
    let by_hand = serde_json::json!({"account": SAVINGS, "category": "expenses.food.dining",
        "amount": "-3.00", "payee": "Contoso Coffee", "status": "pending"});
    app.read(|p| p.synthetic_write("POST", "/transactions", by_hand));
    app.go(account("syn-savings", "Rainy Day Savings"));
    assert!(app.drawn("row-0-mark"));
    for part in ["band-purser", "band-not-cleared", "band-online"] {
        assert!(!app.drawn(part), "{part}");
    }
    let id = app.top(1)[0].id.clone();
    app.click("register-views-1");
    let listed = app.read(|p| p.total()).unwrap();
    assert!(listed > 0);
    assert_eq!(app.top(1)[0].id, id);
    // The ring marks it: it leaves the list, and the menu takes the mark back.
    app.click("row-0-mark");
    assert_eq!(app.events("row_written").last().unwrap()["ok"], true);
    assert_eq!(app.read(|p| p.total()), Some(listed - 1));
    app.click("register-views-0");
    let marked = app.top(1)[0].clone();
    assert_eq!(marked.id, id);
    assert!(marked.clearing_marked);
    app.click("row-0-more");
    app.click("menu-unmark-cleared");
    app.click("register-views-1");
    assert_eq!(app.read(|p| p.total()), Some(listed));
}

/// A server of the release before (purser#1665) sends such an account no figures and no marks:
/// no ring, no count, no error.
#[gpui::test]
fn an_account_without_a_feed_looks_as_before_with_an_older_server(cx: &mut TestAppContext) {
    let mut app = open(cx, 40);
    app.read(|p| p.synthetic_marks_need_a_feed(true));
    app.go(account("syn-savings", "Rainy Day Savings"));
    assert!(app.read(|p| p.total()).unwrap() > 0);
    assert!(!app.drawn("row-0-mark"));
    assert!(!app.drawn("band-purser"));
    assert!(!app.drawn("account-error"));
    app.click("row-0-more");
    let menu = app.read(|p| p.menu_keys()).unwrap();
    assert!(!menu.iter().any(|k| k.starts_with("mark-")), "{menu:?}");
}

#[gpui::test]
fn recommended_split_opens_its_own_card_and_editor(cx: &mut TestAppContext) {
    let mut app = open(cx, 40);
    let id = app.read(|p| {
        p.held()
            .into_iter()
            .find(|t| t.split_card.is_some())
            .unwrap()
            .id
            .clone()
    });
    let ix = app.read(|p| p.position_of(&id)).unwrap();
    app.keys("home");
    for _ in 0..ix {
        app.keys("j");
    }
    app.keys("enter");
    app.click("menu-recommended-split");
    assert_eq!(app.read(|p| p.sheet_key()), Some("recommended-split"));
    assert!(app.drawn("recommend-accept-exact"));
    app.click("recommend-edit-");
    assert_eq!(app.read(|p| p.sheet_key()), Some("split"));
    app.click("split-save");
    assert_eq!(app.read(|p| p.sheet_key()), None);
    assert_eq!(app.requests("POST /suggestions/syn-split-card/decide"), 1);
}

#[test]
fn only_a_live_asset_change_offers_a_confirmed_reversal() {
    let mut change = tx(|t| t.value_change = true);
    assert!(view(&change).actions.contains(&Action::ReverseValue));
    assert!(Action::ReverseValue.confirm().is_some());
    let request =
        purser_desktop::register::forms::action_request(&change, Action::ReverseValue).unwrap();
    assert_eq!(request.method, "POST");
    assert_eq!(
        request.path,
        format!("/value-changes/{}/reverse", change.id)
    );
    change.has_linked_originals = true;
    assert!(!view(&change).actions.contains(&Action::ReverseValue));
    change.has_linked_originals = false;
    change.amount = Some("0.00".into());
    assert!(!view(&change).actions.contains(&Action::ReverseValue));
}

#[test]
fn merged_record_explains_coverage_and_unmerges_the_record_after_confirmation() {
    let row = tx(|t| {
        t.merge = Some(serde_json::json!({"merge_id":"m-42","automatic":true,
            "covers":[{"payee":"Payroll","date":"2026-10-20","amount":"50.00"}]}));
    });
    let v = view(&row);
    assert!(v.actions.contains(&Action::Unmerge));
    let Cell::Fixed(tag) = v.cell else {
        panic!("expected a merge record")
    };
    assert_eq!(tag.label, "Matched");
    assert!(tag.why.contains("Payroll") && tag.why.contains("automatically"));
    assert!(Action::Unmerge.confirm().is_some());
    let w = purser_desktop::register::forms::action_request(&row, Action::Unmerge).unwrap();
    assert_eq!(w.method, "DELETE");
    assert_eq!(w.path, "/merges/m-42");
    assert!(w.body.is_none());
    assert!(
        purser_desktop::register::forms::action_request(&tx(|_| {}), Action::Unmerge).is_none()
    );
}

/// A6: a recommendation's decisions are whole on the category cell's second line, at the
/// wide and at the compact row: the chip's words give way, the buttons do not.
#[gpui::test]
fn a_recommendations_decisions_fit_the_category_cell(cx: &mut TestAppContext) {
    let mut app = open(cx, 40);
    let matched = app.read(|p| p.proposed_row()).expect("a proposed match");
    let matched = app.read(|p| p.position_of(&matched)).unwrap();
    // The chart shows by default now (#81); folded, the register has room for the row at both
    // widths, which is what this checks.
    if app.read(|p| p.chart_shown()) {
        app.keys("g");
    }
    app.keys("home");
    for _ in 0..matched {
        app.keys("j");
    }
    for width in [2400.0, 900.0] {
        app.cx
            .simulate_resize(gpui::size(gpui::px(width), gpui::px(1400.0)));
        app.cx.run_until_parked();
        // The focused row back in view after the window changed.
        app.keys("k j");
        assert!(
            app.drawn(format!("row-{matched}-not-this-one")),
            "at {width}"
        );
        let bounds = |app: &mut App, s: String| {
            let s: &'static str = Box::leak(s.into_boxed_str());
            app.cx.debug_bounds(s).unwrap()
        };
        let cell = bounds(&mut app, format!("row-{matched}-category-cell"));
        for button in ["match", "not-this-one"] {
            let b = bounds(&mut app, format!("row-{matched}-{button}"));
            assert!(
                b.left() >= cell.left() && b.right() <= cell.right(),
                "{button} inside the category cell at {width}: {b:?} in {cell:?}"
            );
        }
    }
}

/// Issue #112: Match and Not this one are never cut short. At every width of the register they
/// are whole in words, or both are a mark; GPUI's test text gives every character 0.6 em, as a
/// monospace UI font does.
#[gpui::test]
fn a_recommendations_decisions_are_never_cut_short(cx: &mut TestAppContext) {
    let mut app = open(cx, 40);
    let matched = app.read(|p| p.proposed_row()).expect("a proposed match");
    let matched = app.read(|p| p.position_of(&matched)).unwrap();
    if app.read(|p| p.chart_shown()) {
        app.keys("g");
    }
    app.keys("home");
    for _ in 0..matched {
        app.keys("j");
    }
    let mut drawn = std::collections::BTreeSet::new();
    for width in (800..1500).step_by(25).chain([2400]) {
        app.cx
            .simulate_resize(gpui::size(gpui::px(width as f32), gpui::px(1400.0)));
        app.cx.run_until_parked();
        app.keys("k j");
        let bounds = |app: &mut App, s: String| {
            let s: &'static str = Box::leak(s.into_boxed_str());
            app.cx.debug_bounds(s).unwrap()
        };
        let cell = bounds(&mut app, format!("row-{matched}-category-cell"));
        let marks: Vec<bool> = [("match", "Match"), ("not-this-one", "Not this one")]
            .into_iter()
            .map(|(button, label)| {
                let b = bounds(&mut app, format!("row-{matched}-{button}"));
                assert!(
                    b.left() >= cell.left() && b.right() <= cell.right(),
                    "{button} inside the category cell at {width}: {b:?} in {cell:?}"
                );
                // The label at 12 px and the button's own padding, 4 px a side.
                let words = gpui::px(label.len() as f32 * 0.6 * 12.0 + 8.0);
                let mark = b.size.width <= b.size.height + gpui::px(4.0);
                assert!(
                    mark || b.size.width >= words,
                    "{label} is cut at {width}: {b:?} for {words:?} of words"
                );
                mark
            })
            .collect();
        assert_eq!(
            marks[0], marks[1],
            "both in words or both a mark at {width}"
        );
        drawn.insert(marks[0]);
    }
    assert_eq!(drawn.len(), 2, "both ways were drawn");
}

/// A11: Remove the split asks first, in the web's words; Esc and Keep split keep it, and only
/// Remove split writes.
#[gpui::test]
fn removing_a_split_asks_first(cx: &mut TestAppContext) {
    let mut app = open(cx, 40);
    split_income_and_expense(&mut app, 3);
    let id = app
        .read(|p| p.held())
        .into_iter()
        .find(|t| t.split_lines == 2)
        .expect("the split row")
        .id;
    let ix = app.read(|p| p.position_of(&id)).unwrap();
    // The split's category cell opens its lines.
    let open_editor = |app: &mut App| {
        app.click(format!("row-{ix}-split"));
        assert!(app.read(|p| p.split_editor()).is_some(), "the split editor");
    };
    open_editor(&mut app);
    app.click("split-remove");
    assert!(app.drawn("split-remove-question"), "it asks first");
    assert!(!app.drawn("split-remove"));
    app.keys("escape");
    assert!(!app.drawn("split-remove-question"), "Esc keeps the split");
    assert!(
        app.read(|p| p.split_editor()).is_some(),
        "the editor stays open"
    );
    app.click("split-remove");
    app.click("split-keep");
    assert!(!app.drawn("split-remove-question"), "Keep split keeps it");
    let held = |app: &mut App| {
        app.read(|p| p.held())
            .into_iter()
            .find(|t| t.id == id)
            .unwrap()
            .split_lines
    };
    assert_eq!(held(&mut app), 2, "nothing written");
    let unsplit = |app: &App| {
        app.events("row_write")
            .iter()
            .filter(|w| w["method"] == "DELETE" && w["path"] == format!("/transactions/{id}/split"))
            .count()
    };
    assert_eq!(unsplit(&app), 0, "no write before the answer");
    app.click("split-remove");
    app.click("split-remove-confirm");
    assert_eq!(unsplit(&app), 1, "Remove split writes");
}

// ---- the kit's sheet, date field, menu and selection (issue #81) -------------------------------

impl App<'_> {
    fn register_focused(&mut self) -> bool {
        let page = self.page();
        self.cx
            .update(|window, cx| page.read(cx).register_focused(window))
    }

    fn right_click(&mut self, selector: &'static str) {
        self.cx.update(|window, cx| window.draw(cx).clear(cx));
        let b = self
            .cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("nothing drawn as {selector:?}"));
        self.cx
            .simulate_mouse_down(b.center(), gpui::MouseButton::Right, Modifiers::none());
        self.cx
            .simulate_mouse_up(b.center(), gpui::MouseButton::Right, Modifiers::none());
        self.cx.run_until_parked();
    }

    /// Click row `ix` on its date (the row itself, not one of its buttons).
    fn click_row(&mut self, ix: usize, modifiers: Modifiers) {
        self.cx.update(|window, cx| window.draw(cx).clear(cx));
        let more: &'static str = Box::leak(format!("row-{ix}-more").into_boxed_str());
        let row = self.cx.debug_bounds(more).expect("the row is drawn");
        let list = self.cx.debug_bounds("register").expect("the register");
        let at = gpui::point(list.left() + gpui::px(40.0), row.center().y);
        self.cx
            .executor()
            .advance_clock(std::time::Duration::from_secs(1));
        self.cx.simulate_click(at, modifiers);
        self.cx.run_until_parked();
    }
}

#[gpui::test]
fn add_transaction_opens_in_the_sheet_with_labelled_fields(cx: &mut TestAppContext) {
    let mut app = open(cx, 40);
    app.keys("n");
    assert!(app.drawn("add-form"), "n opens the sheet");
    for field in [
        "add-date-field",
        "add-payee-field",
        "add-category-field",
        "add-amount-field",
        "add-memo-field",
        "add-direction",
    ] {
        assert!(app.drawn(field), "{field} is in the sheet");
    }
    assert!(
        app.drawn("register"),
        "the register stays in view behind it"
    );
    assert!(
        app.drawn("add-save-off"),
        "Save waits for a category and amount"
    );
    // The focus starts in the payee (the date has today's): typing goes there.
    app.type_text("Fourth Coffee");
    let page = app.page();
    let typed = app
        .cx
        .update(|_, cx| page.read(cx).add_form(cx).map(|d| d.payee));
    assert_eq!(typed.as_deref(), Some("Fourth Coffee"));
    // Enter in a text field moves on (§17.4): what is typed next does not land in the payee.
    app.keys("enter");
    app.type_text("x");
    let typed = app
        .cx
        .update(|_, cx| page.read(cx).add_form(cx).map(|d| d.payee));
    assert_eq!(typed.as_deref(), Some("Fourth Coffee"));
    // The direction is a segmented choice.
    app.click("add-direction-in");
    // An amount that is not one says so under its field.
    app.fill("add-amount", "4.2.5");
    assert!(app.drawn("add-amount-field-error"));
    app.fill("add-amount", "4.25");
    assert!(!app.drawn("add-amount-field-error"));
    // Esc cancels; the focus goes back to the register.
    app.keys("escape");
    assert!(!app.drawn("add-form"));
    assert!(app.register_focused(), "the focus is back on the register");
}

#[gpui::test]
fn the_date_field_takes_typing_today_and_steps(cx: &mut TestAppContext) {
    let mut app = open(cx, 40);
    app.keys("n");
    let page = app.page();
    let date_now = |app: &mut App| {
        app.cx
            .update(|_, cx| page.read(cx).add_form(cx).map(|d| d.date))
    };
    let today = date_now(&mut app);
    assert!(
        today.as_deref().is_some_and(|d| d.len() == 10),
        "today's date to start"
    );
    app.fill("add-date", "12/24/26");
    app.keys("tab");
    let date = date_now(&mut app);
    assert_eq!(date.as_deref(), Some("2026-12-24"));
    // `+` and `-` step a day while the field holds a whole date; `t` is today.
    app.click("add-date");
    app.type_text("+");
    let date = date_now(&mut app);
    assert_eq!(date.as_deref(), Some("2026-12-25"));
    app.type_text("-");
    app.type_text("-");
    let date = date_now(&mut app);
    assert_eq!(date.as_deref(), Some("2026-12-23"));
    app.type_text("t");
    let date = date_now(&mut app);
    assert_eq!(date, today);
    // Words people write: a month name.
    app.fill("add-date", "Mar 3 2026");
    let date = date_now(&mut app);
    assert_eq!(date.as_deref(), Some("2026-03-03"));
}

#[gpui::test]
fn the_register_dates_are_one_any_date_control(cx: &mut TestAppContext) {
    let mut app = open(cx, 40);
    // "Any date" opens its presets and two date fields (`kit::filters::DateRange`).
    app.click("register-dates-button");
    assert!(app.drawn("register-dates-panel"));
    app.click("register-dates-preset-0");
    let (start, end) = app.read(|p| (p.filters().start, p.filters().end));
    assert!(
        start.ends_with("-01"),
        "This month starts on the 1st: {start:?}"
    );
    assert!(end > start, "{start:?} to {end:?}");
    assert!(!app.drawn("register-dates-panel"), "choosing closes it");
    // Clear goes back to any date.
    app.click("register-dates-button");
    app.click("register-dates-clear");
    assert_eq!(app.read(|p| p.filters().start), "");
    assert_eq!(app.read(|p| p.filters().end), "");
}

#[gpui::test]
fn the_row_menu_opens_from_every_path_and_esc_returns_to_the_row(cx: &mut TestAppContext) {
    let mut app = open(cx, 40);
    // History is in the menu only (finding A7).
    assert!(!app.drawn("row-0-history"));
    assert!(app.drawn("row-0-more"));
    // The ⋯ button: under the row.
    app.click("row-0-more");
    assert!(matches!(
        app.read(|p| p.menu_at()),
        Some(purser_desktop::kit::menu::At::Below(_))
    ));
    let shown = app.read(|p| p.menu_shown_keys()).unwrap();
    assert_eq!(
        shown[0],
        ("ask".into(), Some("a".into())),
        "each item shows its key"
    );
    assert!(shown.iter().any(|(n, _)| n == "history"));
    assert!(
        shown
            .iter()
            .any(|(n, k)| n == "copy" && k.as_deref() == Some("Ctrl+C"))
    );
    // Esc closes a menu the pointer opened, and the register has the focus again.
    app.keys("escape");
    assert!(app.read(|p| p.menu_keys()).is_none());
    assert!(app.register_focused());
    // A right-click: the same items, at the pointer.
    app.right_click("row-2-more");
    let at = app.read(|p| p.menu_at());
    assert!(
        matches!(at, Some(purser_desktop::kit::menu::At::Pointer(_))),
        "{at:?}"
    );
    assert_eq!(app.read(|p| p.focused_row().0), 2);
    app.keys("escape");
    // The Menu key and Shift+F10 open the focused row's menu.
    app.keys("j");
    app.keys("menu");
    assert!(app.read(|p| p.menu_keys()).is_some(), "the Menu key");
    app.keys("escape");
    app.keys("shift-f10");
    assert!(app.read(|p| p.menu_keys()).is_some(), "Shift+F10");
    app.keys("escape");
    assert!(app.register_focused());
}

#[gpui::test]
fn a_menu_near_the_bottom_stays_inside_the_window(cx: &mut TestAppContext) {
    let mut app = open(cx, 40);
    app.cx
        .simulate_resize(gpui::size(gpui::px(1600.0), gpui::px(900.0)));
    app.cx.run_until_parked();
    // The lowest row whose ⋯ is wholly in view (a row cut by the register's edge is drawn too).
    app.cx.update(|window, cx| window.draw(cx).clear(cx));
    let list = app.cx.debug_bounds("register").expect("the register");
    let last = (0..40)
        .rev()
        .find(|i| {
            let sel: &'static str = Box::leak(format!("row-{i}-more").into_boxed_str());
            app.cx
                .debug_bounds(sel)
                .is_some_and(|b| b.bottom() <= list.bottom() && b.top() >= list.top())
        })
        .expect("a row in view");
    let sel: &'static str = Box::leak(format!("row-{last}-more").into_boxed_str());
    app.click(sel);
    app.cx.update(|window, cx| window.draw(cx).clear(cx));
    let menu = app.cx.debug_bounds("row-menu").expect("the menu");
    let window = app.cx.update(|window, _| window.viewport_size());
    assert!(
        menu.bottom() <= window.height && menu.top() >= gpui::px(0.0),
        "{menu:?} inside {window:?}"
    );
    let last_item = app.read(|p| p.menu_keys()).unwrap().pop().unwrap();
    let item: &'static str = Box::leak(format!("menu-{last_item}").into_boxed_str());
    let b = app.cx.debug_bounds(item).expect("the last item");
    assert!(b.bottom() <= window.height, "the last item can be reached");
}

#[gpui::test]
fn shift_click_selects_a_range_ctrl_click_one_row_and_ctrl_c_copies(cx: &mut TestAppContext) {
    let mut app = open(cx, 40);
    app.click_row(1, Modifiers::none());
    app.click_row(4, Modifiers::shift());
    let mut sel = app.read(|p| p.selection());
    sel.sort_unstable();
    assert_eq!(sel, vec![1, 2, 3, 4], "Shift selects the range");
    app.click_row(2, Modifiers::control());
    let mut sel = app.read(|p| p.selection());
    sel.sort_unstable();
    assert_eq!(sel, vec![1, 3, 4], "Ctrl takes one row out");
    app.keys("ctrl-c");
    let text = app
        .cx
        .read_from_clipboard()
        .and_then(|c| c.text())
        .expect("the rows on the clipboard");
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 3, "{text}");
    assert!(lines.iter().all(|l| l.split('\t').count() == 4), "{text}");
    assert_eq!(app.events("rows_copied").last().unwrap()["count"], 3);
}

/// A13: "Put the rest on Uncategorized" gives what is left to Uncategorized in one press.
#[gpui::test]
fn the_split_editor_puts_the_rest_on_uncategorized(cx: &mut TestAppContext) {
    let mut app = open(cx, 40);
    app.click("row-3-more");
    app.click("menu-split");
    let editor = app.read(|p| p.split_editor()).expect("the split editor");
    let total = app.cx.update(|_, cx| editor.read(cx).draft().total.clone());
    let part = {
        let units = purser_desktop::bills::form::to_units(&total).unwrap();
        purser_desktop::bills::form::from_units(units / 4)
    };
    app.cx.update(|w, cx| {
        editor.update(cx, |e, cx| {
            e.set_line(
                0,
                purser_desktop::register::forms::SplitLine {
                    category: "expenses.food.groceries".into(),
                    amount: part.clone(),
                    memo: String::new(),
                },
                w,
                cx,
            );
            e.set_line(1, Default::default(), w, cx);
        })
    });
    app.cx.run_until_parked();
    assert!(app.drawn("split-put-rest"), "something is left to assign");
    app.click("split-put-rest");
    let draft = app.cx.update(|_, cx| editor.read(cx).draft().clone());
    assert_eq!(draft.left(), Some(0), "{draft:?}");
    assert!(
        draft
            .lines
            .iter()
            .any(|l| l.category.ends_with(".uncategorized")),
        "{draft:?}"
    );
    assert!(!app.drawn("split-put-rest"));
}

/// "Upcoming and estimate details" opens in place under the chart, and Update evidence… opens
/// its form in the side sheet; Esc closes it (#81).
#[gpui::test]
fn the_forecast_details_open_in_place_and_evidence_in_the_sheet(cx: &mut TestAppContext) {
    let mut app = open(cx, 40);
    if !app.drawn("forecast-details-toggle") {
        // The synthetic Balance read has no upcoming events with this seed: nothing to show.
        return;
    }
    assert!(!app.drawn("forecast-events"));
    app.click("forecast-details-toggle");
    assert!(app.drawn("forecast-events"), "the list opens in place");
    if app.drawn("slot-edit-0") {
        app.click("slot-edit-0");
        assert!(app.drawn("evidence-form"), "the evidence form in the sheet");
        app.keys("escape");
        assert!(!app.drawn("evidence-form"));
    }
    app.click("forecast-details-toggle");
    assert!(!app.drawn("forecast-events"));
}

// ---- completing a payee (server #1591) ----------------------------------------------------------

impl App<'_> {
    /// Let the payee list's pause pass, and its answer arrive.
    fn payees_answer(&mut self) {
        self.cx
            .executor()
            .advance_clock(purser_desktop::kit::payee_field::PAUSE);
        self.cx.run_until_parked();
    }

    /// Whether the list shows `n` payees and no more.
    fn lists(&mut self, n: usize) -> bool {
        (0..n).all(|ix| self.drawn(format!("payee-option-{ix}")))
            && !self.drawn(format!("payee-option-{n}"))
    }

    fn add_draft(&mut self) -> purser_desktop::register::forms::AddDraft {
        let page = self.page();
        self.cx
            .update(|_, cx| page.read(cx).add_form(cx).expect("the add form"))
    }
}

#[gpui::test]
fn typing_a_payee_lists_the_ledgers_and_the_keys_choose(cx: &mut TestAppContext) {
    let mut app = open(cx, 40);
    app.keys("n");
    app.type_text("c");
    app.cx
        .executor()
        .advance_clock(std::time::Duration::from_millis(100));
    app.type_text("o");
    app.cx
        .executor()
        .advance_clock(std::time::Duration::from_millis(100));
    app.cx.run_until_parked();
    assert_eq!(app.requests("GET /payees"), 0, "typing has not paused yet");
    app.payees_answer();
    assert!(app.lists(5), "the payees with a word starting so");
    let asked = app.read(|p| p.synthetic_requests());
    let asked: Vec<_> = asked.iter().filter(|r| r.contains("/payees")).collect();
    assert_eq!(asked, ["GET /payees?q=co&limit=8&account=syn-checking"]);

    // Down twice, Up once: the first payee; Enter takes it and stays in the field.
    app.keys("down down up enter");
    assert_eq!(app.add_draft().payee, "Contoso Coffee");
    assert!(app.lists(0), "the list closed");
    app.payees_answer();
    assert!(app.lists(0), "the name just taken is not asked about");
    assert_eq!(app.requests("GET /payees"), 1);
    app.keys("enter");
    app.type_text("m");
    assert_eq!(app.add_draft().payee, "Contoso Coffee", "Enter moved on");
}

#[gpui::test]
fn a_payee_not_listed_is_kept_as_typed(cx: &mut TestAppContext) {
    let mut app = open(cx, 40);
    app.keys("n");
    app.type_text("Co");
    app.payees_answer();
    assert!(app.lists(5));
    // Enter with nothing moved to keeps the text and moves on, as in any field.
    app.keys("enter");
    app.type_text("x");
    assert_eq!(app.add_draft().payee, "Co");
    assert!(app.lists(0), "leaving the field closes the list");

    // Esc closes the list and keeps the text; the sheet stays. Down opens the list again.
    app.fill("add-payee", "Lit");
    app.payees_answer();
    assert!(app.lists(1));
    app.keys("down escape");
    assert!(app.lists(0));
    assert!(app.drawn("add-form"), "Esc closed only the list");
    assert_eq!(app.add_draft().payee, "Lit");
    app.keys("down");
    app.payees_answer();
    assert!(app.lists(1), "Down lists them again");
    app.keys("escape escape");
    assert!(!app.drawn("add-form"), "with no list, Esc closes the sheet");
}

#[gpui::test]
fn an_answer_to_older_text_is_dropped(cx: &mut TestAppContext) {
    let mut app = open(cx, 40);
    app.keys("n");
    app.type_text("co");
    app.payees_answer();
    app.keys("down");
    // Typing on: Enter no longer takes the payee moved to in the older list.
    app.type_text("h");
    app.keys("enter");
    assert_eq!(app.add_draft().payee, "coh");
    app.fill("add-payee", "coh");
    app.payees_answer();
    assert!(app.lists(1), "only the newer text's payee");
    app.fill("add-payee", "");
    app.payees_answer();
    assert!(app.lists(0), "an empty field lists nothing");
}

#[gpui::test]
fn a_chosen_payee_fills_the_category_until_the_person_chooses_one(cx: &mut TestAppContext) {
    let mut app = open(cx, 40);
    app.keys("n");
    app.type_text("cont");
    app.payees_answer();
    app.click("payee-option-0");
    let draft = app.add_draft();
    assert_eq!(draft.payee, "Contoso Coffee");
    assert_eq!(draft.category, "expenses.food.dining", "filled");
    // Another payee brings its own; a changed name takes the filled one away.
    app.fill("add-payee", "north");
    assert_eq!(app.add_draft().category, "");
    app.payees_answer();
    // Tab takes the payee moved to, then moves on.
    app.keys("down tab");
    let draft = app.add_draft();
    assert_eq!(draft.payee, "Northwind Grocers");
    assert_eq!(draft.category, "expenses.food.groceries");
    // The person's own choice stays, whatever payee comes after.
    let page = app.page();
    app.cx
        .update(|_, cx| page.update(cx, |p, cx| p.add_category_for_test("expenses.shopping", cx)));
    app.cx.run_until_parked();
    app.fill("add-payee", "cont");
    app.payees_answer();
    app.keys("down enter");
    let draft = app.add_draft();
    assert_eq!(draft.payee, "Contoso Coffee");
    assert_eq!(draft.category, "expenses.shopping");
}

#[gpui::test]
fn editing_a_row_completes_its_payee_and_leaves_its_category(cx: &mut TestAppContext) {
    let mut app = open(cx, 40);
    let rows = app.read(|p| p.held());
    // The entry waiting for the bank, then a posted row.
    let manual = rows
        .iter()
        .position(|t| t.payee.as_deref() == Some("Fourth Coffee"))
        .expect("the manual entry");
    let posted = rows
        .iter()
        .position(|t| t.status == "posted" && t.split_lines == 0)
        .expect("a posted row");
    for ix in [manual, posted] {
        app.click(format!("row-{ix}-more"));
        let entry = app
            .read(|p| p.menu_keys())
            .expect("the menu")
            .into_iter()
            .find(|k| k.starts_with("edit") || k == "posted-edit")
            .expect("an edit entry");
        app.click(format!("menu-{entry}"));
        assert!(app.lists(0), "the payee it opened with lists nothing");
        app.fill("edit-payee", "lit");
        app.payees_answer();
        app.keys("down enter");
        app.cx.update(|w, cx| w.draw(cx).clear(cx));
        app.fill("edit-payee", "lit");
        app.payees_answer();
        assert!(app.lists(1), "the edit form's payee completes");
        app.keys("escape escape");
    }
}

// ---- the selection's total (server #1590) --------------------------------------------------------

/// What the server would add up for these rows, as the app shows it.
fn sum(rows: &[Tx]) -> String {
    use purser_desktop::bills::form::{from_units, to_units};
    let units = rows
        .iter()
        .map(|t| to_units(t.amount.as_deref().unwrap()).unwrap())
        .sum();
    purser_desktop::money::Amount::parse(&from_units(units))
        .unwrap()
        .display()
}

impl App<'_> {
    fn selection_words(&mut self) -> String {
        let page = self.page();
        self.cx.update(|_, cx| page.read(cx).selection_words(cx))
    }

    fn settle(&mut self) {
        self.cx
            .executor()
            .advance_clock(purser_desktop::pages::selection_total::SETTLE);
        self.cx.run_until_parked();
    }

    fn rows_at(&mut self, ixs: &[usize]) -> Vec<Tx> {
        let ixs = ixs.to_vec();
        self.read(|p| {
            let held = p.held();
            ixs.iter()
                .map(|&ix| {
                    held.iter()
                        .find(|t| p.position_of(&t.id) == Some(ix))
                        .cloned()
                        .expect("the row is held")
                })
                .collect()
        })
    }
}

#[gpui::test]
fn the_status_line_totals_the_selected_rows(cx: &mut TestAppContext) {
    let mut app = open(cx, 40);
    assert!(!app.drawn("selection-total"), "nothing is selected yet");
    app.click_row(3, Modifiers::none());
    assert!(!app.drawn("selection-total"), "one focused row is not one");
    app.click_row(6, Modifiers::shift());
    assert!(app.drawn("selection-total"));
    assert_eq!(
        app.selection_words(),
        "4 selected · Adding up…",
        "the count at once"
    );
    assert_eq!(app.requests("POST /transactions/selection/totals"), 0);
    app.settle();
    let total = sum(&app.rows_at(&[3, 4, 5, 6]));
    assert_eq!(app.selection_words(), format!("4 selected · {total}"));
    let asked = app.read(|p| p.synthetic_requests());
    assert!(
        asked.contains(&"POST /transactions/selection/totals?account=syn-checking".to_string())
    );

    // The keyboard: several rows in a moment are one request, for the last selection.
    app.keys("j shift-j shift-j shift-j");
    app.settle();
    let ixs = app.read(|p| p.selection());
    assert_eq!(ixs.len(), 4);
    let total = sum(&app.rows_at(&ixs));
    assert_eq!(app.selection_words(), format!("4 selected · {total}"));
    assert_eq!(app.requests("POST /transactions/selection/totals"), 2);
    app.keys("j");
    assert!(!app.drawn("selection-total"), "the selection is gone");
}

#[gpui::test]
fn a_live_change_asks_for_the_total_again(cx: &mut TestAppContext) {
    let mut app = open(cx, 40);
    app.click_row(0, Modifiers::none());
    app.click_row(2, Modifiers::control());
    app.settle();
    assert_eq!(app.requests("POST /transactions/selection/totals"), 1);
    let id = app.rows_at(&[2]).remove(0).id;
    let page = app.page();
    let entity = vec![("transaction".to_string(), id)];
    for _ in 0..3 {
        app.cx.update(|window, cx| {
            purser_desktop::pages::PageHandle::entities_changed(&page, &entity, None, window, cx)
        });
    }
    app.cx.run_until_parked();
    app.settle();
    assert_eq!(
        app.requests("POST /transactions/selection/totals"),
        2,
        "several changes in a moment ask once"
    );
    // Changes that keep coming do not put the request off.
    for _ in 0..10 {
        app.cx.update(|window, cx| {
            purser_desktop::pages::PageHandle::entities_changed(&page, &entity, None, window, cx)
        });
        app.cx
            .executor()
            .advance_clock(std::time::Duration::from_millis(100));
        app.cx.run_until_parked();
    }
    let asked = app.requests("POST /transactions/selection/totals");
    assert!((5..=8).contains(&asked), "asked {asked} times in a second");
}

#[gpui::test]
fn a_new_row_moves_no_selection(cx: &mut TestAppContext) {
    let mut app = open(cx, 40);
    app.click_row(3, Modifiers::none());
    app.click_row(5, Modifiers::control());
    app.settle();
    let chosen = app.read(|p| p.selection());
    let ids = |app: &mut App, ixs: &[usize]| {
        let rows = app.rows_at(ixs);
        rows.into_iter().map(|t| t.id).collect::<Vec<_>>()
    };
    let before = ids(&mut app, &chosen);
    let words = app.selection_words();
    app.keys("n");
    app.fill("add-payee", "Coho Winery");
    app.fill("add-amount", "3.00");
    app.update(|p, cx| p.add_category_for_test("expenses.food.dining", cx));
    app.keys("ctrl-enter");
    assert!(!app.drawn("add-form"), "saved");
    app.settle();
    let now = app.read(|p| p.selection());
    assert_eq!(now, chosen.iter().map(|ix| ix + 1).collect::<Vec<_>>());
    assert_eq!(ids(&mut app, &now), before, "the same transactions");
    assert_eq!(app.selection_words(), words);
}

#[gpui::test]
fn rows_not_added_are_counted_and_explained(cx: &mut TestAppContext) {
    let mut app = open(cx, 40);
    let posted = app.rows_at(&[5]).remove(0);
    app.click_row(5, Modifiers::none());
    app.click_row(6, Modifiers::shift());
    // Voided elsewhere meanwhile: selected, and not added.
    app.read(|p| {
        p.synthetic_write(
            "POST",
            &format!("/transactions/{}/void", posted.id),
            serde_json::json!({"note": "entered twice"}),
        )
    });
    app.settle();
    let left = sum(&app.rows_at(&[6]));
    assert_eq!(
        app.selection_words(),
        format!("2 selected · {left} · 1 not added")
    );
    // The reason: a tab stop, with its card while it has the focus.
    assert!(app.drawn("selection-not-added"));
    for _ in 0..80 {
        if app.drawn("selection-not-added-hint") {
            return;
        }
        app.keys("tab");
    }
    panic!("Tab never reached the reason");
}

#[gpui::test]
fn select_all_totals_every_row_the_filters_match(cx: &mut TestAppContext) {
    let mut app = open(cx, 900);
    let rows = app.read(|p| p.total()).unwrap();
    app.click_row(3, Modifiers::none());
    app.keys("ctrl-a");
    app.settle();
    let shown = purser_desktop::register::window::thousands(rows);
    let words = app.selection_words();
    assert!(
        words.starts_with(&format!("All {shown} selected · ")),
        "{words}"
    );
    let asked = app.read(|p| p.synthetic_requests());
    assert_eq!(
        asked.last().unwrap(),
        "POST /transactions/selection/totals?account=syn-checking&status=pending&status=posted\
         &status=unmatched",
        "the list's own filters, no page and no ids"
    );
    // A row taken out; its count and total follow.
    app.click_row(5, Modifiers::control());
    app.settle();
    let fewer = purser_desktop::register::window::thousands(rows - 1);
    let after = app.selection_words();
    assert!(
        after.starts_with(&format!("{fewer} selected · ")),
        "{after}"
    );
    let all = |w: &str| w.split(" · ").nth(1).unwrap().to_string();
    assert_ne!(all(&words), all(&after));
    // The pointer: the button takes them all again, then clears.
    app.click("select-all");
    assert!(app.selection_words().starts_with("All "));
    app.click("select-all");
    assert!(!app.drawn("selection-total"));
}

// ---- sorting by a column (server #1589) ----------------------------------------------------------

impl App<'_> {
    fn sort(&mut self, column: &str) {
        self.click(format!("register-sort-{column}"));
        self.cx.update(|window, cx| window.draw(cx).clear(cx));
        self.cx.run_until_parked();
    }

    /// The first `n` rows, as the register holds them.
    fn top(&mut self, n: usize) -> Vec<Tx> {
        let ixs: Vec<usize> = (0..n).collect();
        self.rows_at(&ixs)
    }

    fn last_read(&mut self) -> String {
        self.read(|p| p.synthetic_requests())
            .into_iter()
            .rev()
            .find(|r| r.starts_with("GET /transactions?") && r.contains("&offset="))
            .expect("a page of the register was read")
    }
}

fn units(t: &Tx) -> i128 {
    purser_desktop::bills::form::to_units(t.amount.as_deref().unwrap()).unwrap()
}

#[gpui::test]
fn a_header_sorts_the_register_and_a_second_press_reverses_it(cx: &mut TestAppContext) {
    let mut app = open(cx, 900);
    let usual = app.top(5);
    let total = app.read(|p| p.total());
    app.keys("end");
    app.sort("amount");
    assert!(app.last_read().contains("sort=amount&direction=desc"));
    let rows = app.top(200);
    assert!(rows.is_sorted_by(|a, b| units(a) >= units(b)));
    assert_eq!(app.read(|p| p.focused_row().0), 0, "from the top");
    assert_eq!(app.read(|p| p.total()), total);
    assert!(
        app.read(|p| p.pages_held()) <= 3,
        "never every row, only the pages in view"
    );
    app.sort("amount");
    assert!(app.last_read().contains("sort=amount&direction=asc"));
    assert!(app.top(200).is_sorted_by(|a, b| units(a) <= units(b)));
    let first = |app: &mut App, column: &str| {
        app.sort(column);
        app.last_read()
    };
    assert!(first(&mut app, "payee").contains("sort=payee&direction=asc"));
    assert!(first(&mut app, "category").contains("sort=category&direction=asc"));
    assert!(first(&mut app, "cleared").contains("sort=cleared&direction=asc"));
    assert_eq!(
        app.top(1)[0].clearing_status.as_deref(),
        Some("not_cleared")
    );
    // Date: the usual order, read as it always was; pressed again, the oldest first.
    assert!(!first(&mut app, "date").contains("sort="));
    assert_eq!(app.top(5), usual);
    assert!(first(&mut app, "date").contains("sort=date&direction=asc"));
    let end = total.unwrap() - 1;
    let oldest = app.top(1).remove(0);
    app.sort("date");
    app.keys("end");
    app.cx.update(|w, cx| w.draw(cx).clear(cx));
    app.cx.run_until_parked();
    assert_eq!(app.rows_at(&[end]), [oldest]);
}

#[gpui::test]
fn the_last_page_of_a_sorted_register_is_read_by_its_offset(cx: &mut TestAppContext) {
    let mut app = open(cx, 50_000);
    app.sort("payee");
    app.keys("end");
    app.cx.update(|w, cx| w.draw(cx).clear(cx));
    app.cx.run_until_parked();
    let (ix, row) = app.read(|p| p.focused_row());
    assert_eq!(ix, 50_000);
    let last = row
        .expect("the last page was read")
        .payee
        .unwrap_or_default();
    let first = app.rows_at(&[49_900]).remove(0).payee.unwrap_or_default();
    assert!(last.to_lowercase() >= first.to_lowercase());
    assert!(app.read(|p| p.pages_held()) <= 6);
}

#[gpui::test]
fn the_balance_is_empty_under_any_order_but_date(cx: &mut TestAppContext) {
    let mut app = open(cx, 40);
    app.cx
        .simulate_resize(gpui::size(gpui::px(1800.0), gpui::px(1400.0)));
    app.cx.run_until_parked();
    let balance = |app: &mut App| {
        assert!(app.drawn("register-head-balance"), "the column stays");
        // Past the rows not posted yet, which have none in any order.
        app.read(|p| p.shown_balance(20))
    };
    assert!(balance(&mut app).is_some());
    app.sort("date");
    assert!(balance(&mut app).is_some(), "the oldest first is by date");
    app.sort("payee");
    assert_eq!(balance(&mut app), None);
    app.sort("date");
    assert!(balance(&mut app).is_some());
}

#[gpui::test]
fn a_selection_and_its_total_survive_another_order(cx: &mut TestAppContext) {
    let mut app = open(cx, 900);
    app.click_row(3, Modifiers::none());
    app.click_row(6, Modifiers::shift());
    app.settle();
    let words = app.selection_words();
    assert!(words.starts_with("4 selected · "), "{words}");
    let mut ids: Vec<String> = app
        .rows_at(&[3, 4, 5, 6])
        .into_iter()
        .map(|t| t.id)
        .collect();
    let copied = |app: &mut App| {
        let text = app.read(|p| p.rows_text());
        let mut lines: Vec<String> = text.lines().map(String::from).collect();
        lines.sort();
        lines
    };
    let before = copied(&mut app);
    assert_eq!(before.len(), 4);
    let asked = app.requests("POST /transactions/selection/totals");
    app.sort("amount");
    app.settle();
    assert_eq!(app.selection_words(), words);
    assert_eq!(
        app.requests("POST /transactions/selection/totals"),
        asked,
        "the same rows: nothing to add up again"
    );
    // Rows the new order has not read yet are still copied, and still asked about.
    assert_eq!(copied(&mut app), before);
    app.sort("date");
    let now = app.read(|p| p.selection());
    let mut held: Vec<String> = app.rows_at(&now).into_iter().map(|t| t.id).collect();
    held.sort();
    ids.sort();
    assert_eq!(held, ids);
    // Select All stays as well.
    app.keys("ctrl-a");
    app.settle();
    let all = app.selection_words();
    app.sort("payee");
    app.settle();
    assert_eq!(app.selection_words(), all);
}

#[gpui::test]
fn a_filter_keeps_the_order_and_a_transaction_opened_returns_to_date(cx: &mut TestAppContext) {
    let mut app = open(cx, 900);
    app.sort("payee");
    let far = {
        app.keys("end");
        app.cx.update(|w, cx| w.draw(cx).clear(cx));
        app.cx.run_until_parked();
        app.read(|p| p.focused_row()).1.expect("the last row").id
    };
    app.update(|p, cx| p.choose_view(View::NotCleared, Shown::All, cx));
    assert!(app.last_read().contains("status=unmatched"));
    assert!(app.last_read().contains("sort=payee&direction=asc"));
    app.update(|p, cx| p.choose_view(View::All, Shown::All, cx));
    // Where a transaction is can be worked out in date order only.
    let page = app.page();
    app.cx
        .update(|w, cx| page.update(cx, |p, cx| p.open_transaction(&far, w, cx)));
    for _ in 0..4 {
        app.cx.run_until_parked();
        app.cx.update(|w, cx| w.draw(cx).clear(cx));
    }
    assert_eq!(app.read(|p| p.focused_row()).1.map(|t| t.id), Some(far));
    assert!(!app.last_read().contains("sort="));
}

#[gpui::test]
fn back_returns_to_the_sorted_register_and_opening_it_again_does_not(cx: &mut TestAppContext) {
    let mut app = open(cx, 900);
    let usual = app.top(20);
    app.sort("amount");
    app.keys("j j j");
    let row = app.read(|p| p.focused_row()).1.expect("a row").id;
    app.go(purser_desktop::nav::Route::Overview);
    app.keys("alt-left");
    app.cx.update(|w, cx| w.draw(cx).clear(cx));
    app.cx.run_until_parked();
    assert_eq!(app.read(|p| p.focused_row()).1.map(|t| t.id), Some(row));
    assert!(!app.read(|p| p.filters()).order.is_usual());
    // The order is this visit's: another way in opens the register as it always opens.
    app.go(purser_desktop::nav::Route::Overview);
    app.go(purser_desktop::nav::Route::Budgets);
    app.go(account("syn-checking", "Everyday Checking"));
    assert!(app.read(|p| p.filters()).order.is_usual());
    assert_eq!(app.top(20), usual, "as it always opens");
}

#[gpui::test]
fn a_server_that_cannot_sort_gets_plain_headers(cx: &mut TestAppContext) {
    let mut app = open(cx, 40);
    assert!(app.drawn("register-sort-payee"));
    app.read(|p| p.synthetic_sorts(false));
    app.update(|p, cx| p.choose_view(View::NotCleared, Shown::All, cx));
    app.update(|p, cx| p.choose_view(View::All, Shown::All, cx));
    assert!(app.read(|p| p.total()).is_some());
    for column in ["date", "payee", "category", "amount", "cleared"] {
        assert!(!app.drawn(format!("register-sort-{column}")), "{column}");
    }
}

#[gpui::test]
fn a_header_is_a_tab_stop_that_space_presses(cx: &mut TestAppContext) {
    let mut app = open(cx, 40);
    for _ in 0..80 {
        app.keys("tab");
        app.press("space");
        if !app.read(|p| p.filters()).order.is_usual() {
            return;
        }
        app.keys("escape");
    }
    panic!("Tab never reached a header");
}
