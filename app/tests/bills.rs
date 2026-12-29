//! In-process walkthroughs of Bills & income on synthetic data (issue #11), through GPUI's test
//! platform: the keyboard-only path and the pointer path for creating, editing, pausing,
//! resuming and ending a scheduled transaction, and every occurrence action, each from its row's
//! ⋯ menu (L59). The desktop suite repeats them against the test server (tests/desktop, the
//! `bills` check).

use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext};
use gpui_component::Root;
use purser_desktop::commands;
use purser_desktop::config::{Config, StartPage};
use purser_desktop::nav::Route;
use purser_desktop::pages::bills::BillsPage;
use purser_desktop::pages::bills::sheet::ScheduleSheet;
use purser_desktop::shell::agent_panel::AskKind;
use purser_desktop::shell::{self, Shell};
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

struct App<'a> {
    shell: Entity<Shell>,
    cx: &'a mut VisualTestContext,
    report: PathBuf,
}

fn open(cx: &mut TestAppContext) -> App<'_> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    let report = std::env::temp_dir().join(format!(
        "purser-bills-test-{}-{}.jsonl",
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
        synthetic_rows: 40,
        report: Some(report.clone()),
        watch_desktop: false,
        start: Some(StartPage::Route(Route::BillsAndIncome)),
        ..Config::default()
    };
    let s = slot.clone();
    let (_root, vcx) = cx.add_window_view(move |window, cx| {
        let view = shell::build(config, window, cx);
        *s.borrow_mut() = Some(view.clone());
        Root::new(view, window, cx)
    });
    // Tall enough that the form sheet and every card are drawn without scrolling.
    vcx.simulate_resize(gpui::size(gpui::px(1600.0), gpui::px(3200.0)));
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

    /// Press and release a key on the focused control (a focused button activates on release;
    /// `keys` sends only the press).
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
        let selector: &'static str = Box::leak(selector.into().into_boxed_str());
        let b = self
            .cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("nothing drawn as {selector:?}"));
        self.cx.simulate_click(b.center(), Modifiers::none());
        self.cx.run_until_parked();
    }

    fn drawn(&mut self, selector: impl Into<String>) -> bool {
        let selector: &'static str = Box::leak(selector.into().into_boxed_str());
        self.cx.debug_bounds(selector).is_some()
    }

    fn page(&mut self) -> Entity<BillsPage> {
        let shell = self.shell.clone();
        self.cx.update(|_, cx| {
            shell
                .read(cx)
                .page_view()
                .downcast::<BillsPage>()
                .expect("the Bills & income page")
        })
    }

    fn sheet(&mut self) -> Option<Entity<ScheduleSheet>> {
        let page = self.page();
        self.cx.update(|_, cx| page.read(cx).sheet().cloned())
    }

    /// (key, accessible name) of each row, in order.
    fn rows(&mut self) -> Vec<(String, String)> {
        let page = self.page();
        self.cx.update(|_, cx| page.read(cx).row_names())
    }

    fn key_of(&mut self, who: &str) -> String {
        self.rows()
            .into_iter()
            .find(|(_, n)| n.starts_with(&format!("{who}, ")))
            .unwrap_or_else(|| panic!("no row for {who}"))
            .0
    }

    fn focused(&mut self) -> Option<String> {
        let page = self.page();
        self.cx.update(|_, cx| page.read(cx).focused())
    }

    /// Open a row's or an occurrence's ⋯ menu with the pointer and choose an item.
    fn menu_choose(&mut self, id: &str, entry: &str) {
        self.click(format!("bills-more-{id}"));
        assert!(
            self.menu()
                .is_some_and(|(e, _)| e.contains(&entry.to_string())),
            "{entry} in the menu of {id}: {:?}",
            self.menu()
        );
        self.click(format!("bills-menu-{entry}"));
        assert!(self.menu().is_none(), "choosing closes the menu");
    }

    /// The open menu's entries and the selected one.
    fn menu(&mut self) -> Option<(Vec<String>, usize)> {
        let page = self.page();
        self.cx.update(|_, cx| {
            page.read(cx)
                .menu()
                .map(|(e, s)| (e.into_iter().map(String::from).collect(), s))
        })
    }

    /// The page's list itself holds the focus (not a menu, a field or a sheet).
    fn list_focused(&mut self) -> bool {
        let page = self.page();
        self.cx.update(|w, cx| page.read(cx).list_focused(w))
    }

    fn route(&mut self) -> Route {
        let shell = self.shell.clone();
        self.cx.update(|_, cx| shell.read(cx).route(cx))
    }

    fn question(&mut self) -> Option<(AskKind, String)> {
        let shell = self.shell.clone();
        self.cx.update(|_, cx| {
            shell
                .read(cx)
                .question(cx)
                .map(|(m, label)| (ask_kind(m), label))
        })
    }

    /// Set a choice in the open sheet, as choosing it does.
    fn choose(&mut self, key: &str, value: &str) {
        let sheet = self.sheet().expect("the sheet is open");
        let (k, v) = (key.to_string(), value.to_string());
        self.cx
            .update(|_, cx| sheet.update(cx, |s, cx| s.set(&k, &v, cx)));
        self.cx.run_until_parked();
    }

    /// Replace a text field's words by typing, as a person does (select all, type).
    fn fill(&mut self, selector: impl Into<String>, text: &str) {
        self.click(selector);
        self.keys("ctrl-a backspace");
        self.type_text(text);
    }

    fn form(&mut self, key: &str) -> String {
        let sheet = self.sheet().expect("the sheet is open");
        let k = key.to_string();
        self.cx.update(|_, cx| sheet.read(cx).form.get(&k))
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

    fn last(&self, kind: &str) -> serde_json::Value {
        self.events(kind)
            .last()
            .cloned()
            .unwrap_or_else(|| panic!("no {kind} event"))
    }
}

impl Drop for App<'_> {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.report);
    }
}

#[gpui::test]
fn the_page_lists_schedules_under_their_accounts(cx: &mut TestAppContext) {
    let mut app = open(cx);
    assert_eq!(app.route(), Route::BillsAndIncome);
    let loaded = app.last("bills_loaded");
    assert_eq!(loaded["status"], "active");
    assert_eq!(loaded["groups"], 2, "Everyday Checking and the card");
    let rows = app.rows();
    let names: Vec<&str> = rows.iter().map(|(_, n)| n.as_str()).collect();
    assert_eq!(names.len(), 5, "{names:?}");
    assert!(names[0].starts_with("Example Corp Payroll, $3,250.00, Salary, every 2 weeks on Friday, next due Dec 18, 2026, active"));
    assert!(names[1].starts_with("Lucerne Utilities, estimated minus $112.40, Power"));
    assert!(names[2].starts_with("Transfer to Northwind Rewards Card, pays balance, Transfer"));
    assert!(
        names[4].starts_with("Transfer from Everyday Checking"),
        "the card's side"
    );
    assert!(
        app.drawn("bills-suggestions"),
        "two suggestions await a decision"
    );
    // The paused schedule shows under Paused.
    let page = app.page();
    app.cx
        .update(|_, cx| page.update(cx, |p, cx| p.choose_status("paused", cx)));
    app.cx.run_until_parked();
    let rows = app.rows();
    assert_eq!(rows.len(), 1);
    assert!(rows[0].1.starts_with("Example Streaming, minus $15.99"));
}

#[gpui::test]
fn keyboard_only_walkthrough(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let first = app.rows()[0].0.clone();
    assert_eq!(app.focused(), Some(first));

    // o shows the focused row's occurrences; j moves into them; a asks about one.
    app.keys("j o");
    let open = app.last("bills_occurrences");
    assert_eq!(open["instances"], 3);
    app.keys("j");
    let tx = app.focused().unwrap();
    assert!(!tx.contains(':'), "the focus is on an occurrence: {tx}");
    app.keys("a");
    assert_eq!(
        app.question(),
        Some((
            AskKind::Ask,
            "Scheduled item · Lucerne Utilities · Dec 18, 2026".into()
        ))
    );
    app.keys("escape");
    // o on an occurrence hides its schedule's panel; the focus goes back to the row.
    app.keys("o");
    assert_eq!(app.last("bills_occurrences")["open"], false);
    let utilities = app.key_of("Lucerne Utilities");
    assert_eq!(app.focused(), Some(utilities.clone()));

    // e edits; typing changes the payee; Ctrl+Enter saves.
    app.keys("e");
    assert_eq!(app.last("bills_sheet")["open"], "edit");
    assert_eq!(app.form("payee"), "Lucerne Utilities");
    app.fill("bills-form-payee", "Lucerne Power");
    assert_eq!(app.form("payee"), "Lucerne Power");
    app.keys("ctrl-enter");
    let saved = app.last("bills_saved");
    assert_eq!(saved["method"], "PATCH");
    assert_eq!(saved["ok"], true, "{saved}");
    assert!(app.sheet().is_none());
    let power = app.key_of("Lucerne Power");
    assert_eq!(
        app.focused(),
        Some(power.clone()),
        "the row keeps the focus"
    );

    // Pause from the palette (it has no key of its own); the paused row leaves Active.
    app.keys("ctrl-k");
    app.type_text("pause or resume");
    app.keys("enter");
    let act = app.last("bills_action");
    assert_eq!(
        (act["verb"].as_str(), act["ok"].as_bool()),
        (Some("pause"), Some(true))
    );
    assert!(!app.rows().iter().any(|(k, _)| *k == power));
    let page = app.page();
    app.cx
        .update(|_, cx| page.update(cx, |p, cx| p.choose_status("all", cx)));
    app.cx.run_until_parked();
    let power = app.key_of("Lucerne Power");
    let ix = app.rows().iter().position(|(k, _)| *k == power).unwrap();
    app.keys("home");
    for _ in 0..ix {
        app.keys("j");
    }
    assert_eq!(app.focused(), Some(power.clone()));
    app.keys("ctrl-k");
    app.type_text("pause or resume");
    app.keys("enter");
    assert_eq!(app.last("bills_action")["verb"], "resume");

    // End asks first: Esc keeps it; the End button (Tab, Enter) ends it.
    app.keys("ctrl-k");
    app.type_text("end scheduled");
    app.keys("enter");
    assert_eq!(app.last("bills_confirm")["open"], true);
    app.keys("escape");
    assert_eq!(app.last("bills_confirm")["ended"], false);
    assert_eq!(app.events("bills_action").len(), 2, "nothing ended");
    app.keys("ctrl-k");
    app.type_text("end scheduled");
    app.keys("enter");
    let page = app.page();
    let at = |app: &mut App| app.cx.update(|w, cx| page.read(cx).confirm_focus(w));
    assert_eq!(at(&mut app), Some("cancel"));
    app.keys("tab");
    assert_eq!(at(&mut app), Some("end"));
    app.press("enter");
    assert_eq!(app.last("bills_confirm")["ended"], true);
    let act = app.last("bills_action");
    assert_eq!(
        (act["verb"].as_str(), act["ok"].as_bool()),
        (Some("end"), Some(true))
    );
    let ended = app.rows().into_iter().find(|(k, _)| *k == power).unwrap().1;
    assert!(ended.ends_with(", ended"), "{ended}");

    // n starts a new one; Esc cancels it.
    app.keys("n");
    assert_eq!(app.last("bills_sheet")["open"], "new");
    app.keys("escape");
    assert!(app.sheet().is_none());

    // Detect now, from the palette.
    app.keys("ctrl-k");
    app.type_text("detect now");
    app.keys("enter");
    assert_eq!(app.events("bills_detect").len(), 1);
}

#[gpui::test]
fn pointer_creates_a_schedule_with_split_lines(cx: &mut TestAppContext) {
    let mut app = open(cx);
    app.click("page-add");
    assert_eq!(app.form("account"), "assets.everyday_checking");
    app.choose("target", "expenses.utilities");
    app.fill("bills-form-payee", "Example Water & Power");
    app.fill("bills-form-amount", "-95.00");
    app.choose("cadence", "semimonthly");
    app.fill("bills-form-day2", "28");
    app.click("bills-form-split");
    app.choose("amount_type", "estimated");
    assert_eq!(
        app.form("amount_match"),
        "any",
        "estimated proposes Any amount"
    );
    // Two lines from a recent split, then one more by hand.
    app.click("bills-line-pick");
    app.click("bills-line-pick-0");
    app.click("bills-line-add");
    let sheet = app.sheet().unwrap();
    let lines = app.cx.update(|_, cx| sheet.read(cx).form.lines.lines.len());
    assert_eq!(lines, 3);
    app.click("bills-line-2-remove");
    app.choose("payee_match", "contains");
    app.fill("bills-text-0", "LUCERNE UTIL");
    let sheet = app.sheet().unwrap();
    let why = app.cx.update(|_, cx| {
        let f = &sheet.read(cx).form;
        format!(
            "{:?} {:?} {:?} {}",
            f.problems(),
            f.lines.problem(),
            f.lines.lines,
            f.rrule()
        )
    });
    assert!(
        app.cx.update(|_, cx| sheet.read(cx).form.can_save()),
        "{why}"
    );
    app.click("bills-form-save");
    let saved = app.last("bills_saved");
    assert_eq!(
        (saved["method"].as_str(), saved["ok"].as_bool()),
        (Some("POST"), Some(true)),
        "{saved}"
    );
    let name = app
        .rows()
        .into_iter()
        .find(|(_, n)| n.starts_with("Example Water & Power"))
        .expect("the new row")
        .1;
    assert!(name.contains("semi-monthly on the 13 & 28"), "{name}");
    assert!(name.contains("estimated minus $95.00"), "{name}");
}

/// purser#1675: a card payment of the spending so far leaves later payments without an estimate,
/// and Statements to average shows only for a choice that averages. A server that does not know
/// the choice refuses it: its words stand in the form, which stays open with what was chosen.
#[gpui::test]
fn a_card_payment_can_be_the_spending_so_far(cx: &mut TestAppContext) {
    let mut app = open(cx);
    app.keys("n");
    app.choose("target", "[liabilities.northwind_rewards_card]");
    assert!(app.drawn("bills-form-payment_amount"));
    assert!(!app.drawn("bills-form-later_estimate"));
    app.choose("payment_amount", "statement_balance");
    assert!(app.drawn("bills-form-later_window"));
    app.choose("payment_amount", "cycle_to_date");
    assert_eq!(app.form("later_estimate"), "none");
    assert!(app.drawn("bills-form-later_estimate"));
    assert!(!app.drawn("bills-form-later_window"));
    app.choose("later_estimate", "statement_average");
    assert!(app.drawn("bills-form-later_window"));
    app.choose("later_estimate", "none");

    let page = app.page();
    app.cx
        .update(|_, cx| page.read(cx).synthetic_without_spending_so_far());
    app.click("bills-form-save");
    let saved = app.last("bills_saved");
    assert_eq!(saved["ok"], false, "{saved}");
    let words = saved["error"].as_str().unwrap();
    assert!(
        words.starts_with("payment_amount: Input should be"),
        "{words}"
    );
    assert!(app.drawn("bills-form-error"));
    assert_eq!(app.form("payment_amount"), "cycle_to_date");

    app.choose("payment_amount", "statement_balance");
    assert_eq!(app.form("later_estimate"), "statement_average");
    app.click("bills-form-save");
    assert_eq!(app.last("bills_saved")["ok"], true);
}

/// The form's three groups, everything in view: no part of it waits behind a disclosure, and the
/// split is one button until it is opened (purser#1622).
#[gpui::test]
fn the_form_is_three_groups_with_nothing_hidden(cx: &mut TestAppContext) {
    use purser_desktop::bills::form;
    let mut app = open(cx);
    app.keys("n");
    let top = |app: &mut App, s: &'static str| app.cx.debug_bounds(s).expect(s).top();
    let tops = [
        "bills-group-what",
        "bills-group-when",
        "bills-group-matching",
    ]
    .map(|s| top(&mut app, s));
    assert!(tops[0] < tops[1] && tops[1] < tops[2], "{tops:?}");
    assert_eq!(form::WHAT_IT_IS.0, "What it is");
    assert_eq!(form::WHEN, "When it happens");
    assert_eq!(
        form::HOW_MATCHED.0,
        "How Purser matches it to a transaction"
    );
    for field in [
        "bills-form-account",
        "bills-form-memo",
        "bills-form-date_type",
        "bills-form-payee_match",
        "bills-form-amount_match",
        "bills-form-match_days",
        "bills-bank-text-words",
    ] {
        assert!(app.drawn(field), "{field}");
    }
    assert!(!app.drawn("bills-line-add"));
    app.click("bills-form-split");
    assert!(app.drawn("bills-line-0-amount") && app.drawn("bills-line-add"));
    app.click("bills-line-clear");
    assert!(
        app.drawn("bills-form-split") && !app.drawn("bills-line-0-amount"),
        "Remove split closes the box"
    );
}

/// The three criteria, by keyboard and pointer: the preview follows what is typed, the texts are
/// a list, and an edit opens with what was saved (purser#1622).
#[gpui::test]
fn the_criteria_and_the_preview_follow_the_form(cx: &mut TestAppContext) {
    let mut app = open(cx);
    app.keys("n");
    app.choose("target", "expenses.utilities");
    app.fill("bills-form-payee", "Lucerne Util");
    app.fill("bills-form-amount", "-86.00");
    app.fill("bills-form-day", "18");
    let preview = |app: &mut App| {
        app.cx
            .executor()
            .advance_clock(std::time::Duration::from_millis(400));
        app.cx.run_until_parked();
        let sheet = app.sheet().unwrap();
        app.cx
            .update(|_, cx| sheet.read(cx).preview_for_test())
            .expect("a preview")
    };
    let (count, rows) = preview(&mut app);
    assert_eq!(count, "1 of 5 match");
    assert_eq!(
        rows,
        [
            "Dec 12, 2026, NORTHWIND GROCERS 0042, minus $64.20, bank text, amount and date differ",
            "Dec 3, 2026, EXAMPLE STREAMING, minus $15.99, bank text, amount and date differ",
            "Nov 18, 2026, LUCERNE UTIL ONLINE PMT, minus $86.00, matches",
            "Nov 2, 2026, LUCERNE UTIL ONLINE PMT, minus $86.00, date differs",
            "Oct 18, 2026, LUCERNE UTIL ONLINE PMT, minus $91.40, amount differs",
        ]
    );
    // Give or take, as an amount; nothing typed yet is what Save waits for.
    app.choose("amount_match", "within");
    let sheet = app.sheet().unwrap();
    assert_eq!(
        app.cx.update(|_, cx| sheet.read(cx).form.problems()),
        ["Enter an amount or a percent to save."]
    );
    app.fill("bills-form-within_amount", "10");
    assert_eq!(preview(&mut app).0, "2 of 5 match");

    // The texts: two, one also inside a longer word, and the first taken out again.
    app.choose("payee_match", "contains");
    assert_eq!(preview(&mut app).0, "0 of 5 match", "no text yet");
    app.fill("bills-text-0", "NOT THIS ONE");
    app.click("bills-text-add");
    app.type_text("CERNE UT");
    assert_eq!(preview(&mut app).0, "0 of 5 match", "whole words");
    app.click("bills-text-1-anywhere");
    assert_eq!(preview(&mut app).0, "2 of 5 match");
    app.click("bills-text-0-remove");
    assert!(!app.drawn("bills-text-1"));
    app.click("bills-form-save");
    let saved = app.last("bills_saved");
    assert_eq!(saved["ok"], true, "{saved}");

    // The edit opens with the same criteria.
    let key = app.key_of("Lucerne Util");
    app.menu_choose(&key, "edit");
    let sheet = app.sheet().unwrap();
    let (texts, within) = app.cx.update(|_, cx| {
        let f = &sheet.read(cx).form;
        (f.texts.clone(), f.get("within_amount"))
    });
    assert_eq!(
        (texts.len(), texts[0].text.as_str(), texts[0].anywhere),
        (1, "CERNE UT", true)
    );
    assert_eq!(within, "10.00");
    assert_eq!(preview(&mut app).0, "2 of 5 match");
}

/// The split's buttons that go with a press hand the focus on inside the sheet, so its keys keep
/// working (purser#1622).
#[gpui::test]
fn the_splits_buttons_keep_the_focus_in_the_sheet(cx: &mut TestAppContext) {
    use gpui::Focusable as _;
    let mut app = open(cx);
    app.keys("n");
    for button in ["bills-form-split", "bills-line-clear"] {
        app.click(button);
        app.cx.update(|window, cx| window.draw(cx).clear(cx));
        let sheet = app.sheet().unwrap();
        let on_a_control = app.cx.update(|window, cx| {
            let sheet = sheet.focus_handle(cx);
            sheet.contains_focused(window, cx) && !sheet.is_focused(window)
        });
        assert!(on_a_control, "{button}");
    }
    app.press("enter");
    assert!(app.drawn("bills-line-0-amount"), "Split… has the focus");
    app.keys("escape");
    assert!(app.sheet().is_none(), "Esc still closes the sheet");
}

/// Ten texts at most, and each no longer than the server takes.
#[gpui::test]
fn the_bank_texts_keep_the_servers_limits(cx: &mut TestAppContext) {
    let mut app = open(cx);
    app.keys("n");
    app.choose("payee_match", "contains");
    app.fill("bills-text-0", &"A".repeat(200));
    app.type_text("B");
    let sheet = app.sheet().unwrap();
    let first = app
        .cx
        .update(|_, cx| sheet.read(cx).form.texts[0].text.clone());
    assert_eq!(first, "A".repeat(200));
    for _ in 1..10 {
        app.click("bills-text-add");
    }
    assert!(app.drawn("bills-text-9") && app.drawn("bills-text-add-off"));
    app.click("bills-text-add-off");
    assert!(!app.drawn("bills-text-10"));
    app.click("bills-text-9-remove");
    assert!(app.drawn("bills-text-add"));
}

#[gpui::test]
fn pointer_pause_resume_end_and_occurrence_actions(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let rent = app.key_of("Example Property Co");
    // One ⋯ menu per row: its own buttons are not drawn beside it.
    assert!(app.drawn(format!("bills-more-{rent}")));
    for gone in ["occurrences", "edit", "pause", "end"] {
        assert!(!app.drawn(format!("bills-{gone}-{rent}")), "{gone}");
    }
    app.menu_choose(&rent, "pause");
    assert_eq!(app.last("bills_action")["verb"], "pause");
    let page = app.page();
    app.cx
        .update(|_, cx| page.update(cx, |p, cx| p.choose_status("all", cx)));
    app.cx.run_until_parked();
    app.click(format!("bills-more-{rent}"));
    assert_eq!(
        app.menu().unwrap().0,
        ["occurrences", "edit", "resume", "end"],
        "a paused row offers Resume"
    );
    app.click("bills-menu-resume");
    assert_eq!(app.last("bills_action")["verb"], "resume");
    assert!(app.list_focused(), "the focus is back on the row");

    // Occurrences: Skip the first, Override the next, Reset it, Enter it.
    app.menu_choose(&rent, "occurrences");
    assert_eq!(app.last("bills_occurrences")["instances"], 3);
    app.click(format!("bills-cells-{rent}"));
    app.keys("j");
    let first = app.focused().unwrap();
    app.menu_choose(&first, "skip");
    let act = app.last("bills_occurrence_action");
    assert_eq!(
        (act["verb"].as_str(), act["ok"].as_bool()),
        (Some("skip"), Some(true))
    );
    assert!(!app.drawn(format!("bills-occ-{first}")));
    app.click(format!("bills-cells-{rent}"));
    app.keys("j");
    let next = app.focused().unwrap();
    app.menu_choose(&next, "override");
    app.fill(format!("bills-override-amount-{next}"), "-1700.00");
    app.click("bills-override-save");
    assert_eq!(app.last("bills_occurrence_action")["verb"], "override");
    assert!(
        app.list_focused(),
        "the form closed: the focus is on the row"
    );
    assert_eq!(app.focused().as_deref(), Some(next.as_str()));
    app.menu_choose(&next, "reset");
    assert_eq!(app.last("bills_occurrence_action")["verb"], "reset");
    app.click(format!("bills-more-{next}"));
    assert!(
        !app.menu().unwrap().0.contains(&"reset".to_string()),
        "Reset is offered only on an override"
    );
    app.click("bills-menu-enter");
    let act = app.last("bills_occurrence_action");
    assert_eq!(
        (act["verb"].as_str(), act["ok"].as_bool()),
        (Some("enter"), Some(true))
    );
    assert!(
        !app.drawn(format!("bills-more-{next}")),
        "entered: no more actions"
    );

    // Evidence on the last occurrence.
    app.click(format!("bills-cells-{rent}"));
    app.keys("j j");
    let last = app.focused().unwrap();
    app.menu_choose(&last, "evidence");
    app.fill("bills-evidence-as-of", "2026-12-13");
    app.fill("bills-evidence-note", "Lease renewal letter");
    app.click("bills-evidence-save");
    assert_eq!(app.last("bills_occurrence_action")["verb"], "evidence");
    // B5: saved, the form closes and the focus is back on the occurrence.
    assert!(!app.drawn("bills-evidence-cancel"), "the form closed");
    assert!(app.list_focused());
    assert_eq!(app.focused().as_deref(), Some(last.as_str()));
    // Its Cancel closes it without saving.
    app.menu_choose(&last, "evidence");
    assert!(app.drawn("bills-evidence-cancel"));
    app.click("bills-evidence-cancel");
    assert!(!app.drawn("bills-evidence-cancel"));
    assert_eq!(app.focused().as_deref(), Some(last.as_str()));

    // A card payment's occurrence takes its statement balance.
    let card = app.key_of("Transfer to Northwind Rewards Card");
    app.menu_choose(&card, "occurrences");
    app.click(format!("bills-cells-{card}"));
    app.keys("j");
    let tx = app.focused().unwrap();
    app.menu_choose(&tx, "statement");
    app.fill(format!("bills-statement-balance-{tx}"), "845.12");
    app.fill(format!("bills-statement-closed-{tx}"), "2026-12-01");
    app.click("bills-statement-save");
    let act = app.last("bills_occurrence_action");
    assert_eq!(
        (act["verb"].as_str(), act["ok"].as_bool()),
        (Some("statement"), Some(true))
    );

    // End asks first; Cancel keeps it, End ends it; an ended row's menu has only its
    // occurrences.
    app.menu_choose(&rent, "end");
    app.click("bills-confirm-cancel");
    assert_eq!(app.last("bills_confirm")["ended"], false);
    app.menu_choose(&rent, "end");
    app.click("bills-confirm-end");
    assert_eq!(app.last("bills_action")["verb"], "end");
    app.click(format!("bills-more-{rent}"));
    assert_eq!(app.menu().unwrap().0, ["occurrences"]);
}

/// The ⋯ menu from the keyboard, as the register's (L47, L59): Enter on a row opens it on its
/// first item; j/k and the arrows move (round the ends), Home and End go to the ends, Enter
/// chooses, Esc closes; the focus is back on the row either way. The page's own letter keys
/// stay (L35), and a press outside closes the menu.
#[gpui::test]
fn the_row_menu_from_the_keyboard(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let first = app.rows()[0].0.clone();
    assert_eq!(app.focused().as_deref(), Some(first.as_str()));

    app.keys("enter");
    let open = app.last("bills_menu");
    assert_eq!(open["open"], true);
    assert_eq!(open["item"], first.as_str());
    assert_eq!(
        app.menu(),
        Some((
            vec![
                "occurrences".into(),
                "edit".into(),
                "pause".into(),
                "end".into()
            ],
            0
        ))
    );
    assert!(!app.list_focused(), "the menu has the focus");
    app.keys("j");
    assert_eq!(app.menu().unwrap().1, 1);
    app.keys("k k");
    assert_eq!(
        app.menu().unwrap().1,
        3,
        "k on the first item goes round to the last"
    );
    app.keys("home");
    assert_eq!(app.menu().unwrap().1, 0);
    app.keys("end");
    assert_eq!(app.menu().unwrap().1, 3);
    app.keys("down");
    assert_eq!(app.menu().unwrap().1, 0);
    // The letter keys do nothing while the menu is open; Esc closes it.
    app.keys("o");
    assert!(app.events("bills_occurrences").is_empty());
    app.keys("escape");
    assert!(app.menu().is_none());
    assert_eq!(app.last("bills_menu")["open"], false);
    assert!(app.list_focused(), "Esc gives the focus back to the row");
    assert_eq!(app.focused().as_deref(), Some(first.as_str()));
    assert!(app.events("bills_action").is_empty(), "nothing ran");

    // Enter, j, Enter: Edit… opens the form; Esc closes it and the row keeps the focus.
    app.keys("enter j enter");
    assert_eq!(app.last("bills_menu_choice")["entry"], "edit");
    assert_eq!(app.last("bills_sheet")["open"], "edit");
    app.keys("escape");
    assert!(app.sheet().is_none());
    assert!(app.list_focused());

    // Show occurrences, then an occurrence's menu: Override… opens its form with the focus in
    // the amount; Esc closes the form and the focus is back on the occurrence.
    let utilities = app.key_of("Lucerne Utilities");
    app.keys("j");
    assert_eq!(app.focused().as_deref(), Some(utilities.as_str()));
    app.keys("enter enter");
    assert_eq!(app.last("bills_occurrences")["open"], true);
    assert!(app.list_focused());
    app.keys("j enter");
    let tx = app.focused().unwrap();
    assert!(!tx.contains(':'), "the focus is on an occurrence: {tx}");
    let (entries, _) = app.menu().expect("the occurrence's menu");
    assert_eq!(entries[..2], ["enter", "override"], "{entries:?}");
    assert!(entries.contains(&"evidence".to_string()), "{entries:?}");
    assert_eq!(
        entries.last().map(String::as_str),
        Some("skip"),
        "{entries:?}"
    );
    // Actions in the menu, information on the row: the certainty is the row's disclosure.
    assert!(!entries.contains(&"certainty".to_string()), "{entries:?}");
    assert!(
        app.drawn(format!("bills-details-{tx}")),
        "an estimated occurrence's certainty is a disclosure on its row"
    );
    app.keys("j enter");
    assert_eq!(app.last("bills_menu_choice")["entry"], "override");
    assert!(app.drawn(format!("bills-override-amount-{tx}")));
    assert!(!app.list_focused(), "the form's amount has the focus");
    app.keys("escape");
    assert!(!app.drawn(format!("bills-override-amount-{tx}")));
    assert!(app.list_focused());
    assert_eq!(app.focused().as_deref(), Some(tx.as_str()));
    assert!(
        app.events("bills_occurrence_action").is_empty(),
        "Esc saved nothing"
    );

    // The schedule's menu says Hide occurrences while they are shown; `o` still hides them.
    app.keys("k");
    assert_eq!(app.focused().as_deref(), Some(utilities.as_str()));
    app.keys("enter");
    assert_eq!(app.menu().unwrap().0[0], "occurrences");
    assert!(app.drawn("bills-menu-occurrences"));
    app.keys("escape o");
    assert_eq!(app.last("bills_occurrences")["open"], false);

    // A press outside the menu closes it.
    app.click(format!("bills-more-{utilities}"));
    assert!(app.menu().is_some());
    app.click(format!("bills-cells-{first}"));
    assert!(app.menu().is_none());
    assert!(app.list_focused());
    assert_eq!(app.focused().as_deref(), Some(first.as_str()));
}

#[gpui::test]
fn links_stay_in_the_app(cx: &mut TestAppContext) {
    let mut app = open(cx);
    app.click("bills-attention-link");
    assert_eq!(app.route(), Route::NeedsAttention { type_key: None });
    app.keys("ctrl-k");
    app.type_text("bills");
    app.keys("enter");
    app.click("bills-forecast-0");
    assert!(matches!(app.route(), Route::Account { ref name, .. } if name == "Everyday Checking"));
    // B4: with its 30-day forecast on and the chart shown, as the web's `?forecast=30`.
    let shell = app.shell.clone();
    let (forecast, shown) = app.cx.update(|_, cx| {
        let page = shell
            .read(cx)
            .page_view()
            .downcast::<purser_desktop::pages::account::AccountPage>()
            .expect("the account page");
        let page = page.read(cx);
        (page.chart_forecast(cx), page.chart_shown())
    });
    assert_eq!(forecast, Some(30));
    assert!(shown, "the chart shows");
}

/// B4: View forecast on an account whose chart opens without a forecast (a loan, a brokerage
/// account) still turns it on.
#[gpui::test]
fn view_forecast_turns_the_forecast_on_for_any_account(cx: &mut TestAppContext) {
    let app = open(cx);
    let shell = app.shell.clone();
    let (id, name) = app.cx.update(|_, cx| {
        let s = shell.read(cx).state().read(cx).session.clone();
        let a = s
            .groups
            .iter()
            .flat_map(|g| &g.accounts)
            .find(|a| a.account_type == "brokerage")
            .expect("a synthetic brokerage account")
            .clone();
        (a.id, a.name)
    });
    app.cx
        .update(|w, cx| purser_desktop::pages::account::open_with_forecast(id, name, w, cx));
    app.cx.run_until_parked();
    let forecast = app.cx.update(|_, cx| {
        shell
            .read(cx)
            .page_view()
            .downcast::<purser_desktop::pages::account::AccountPage>()
            .expect("the account page")
            .read(cx)
            .chart_forecast(cx)
    });
    assert_eq!(forecast, Some(30));
}

/// Needs attention's "Edit schedule" on a late bill (the web's `/schedules?edit=<id>`): the page
/// lists every status, focuses the schedule's row and opens its form; closing the form leaves
/// the focus on that row. A schedule that is not listed opens nothing.
#[gpui::test]
fn a_schedule_link_opens_its_form(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let id_of = |key: &str| key.split_once(':').expect("account:schedule").1.to_string();
    let lucerne = app.key_of("Lucerne Utilities");
    let page = app.page();
    app.cx
        .update(|_, cx| page.update(cx, |p, cx| p.choose_status("paused", cx)));
    app.cx.run_until_parked();
    let streaming = app.key_of("Example Streaming");

    let go = |app: &mut App, id: String| {
        app.cx.update(|window, cx| {
            shell::navigate(Route::EditSchedule { id }, window, cx);
        });
        app.cx.run_until_parked();
        app.cx.update(|window, cx| window.draw(cx).clear(cx));
        app.cx.run_until_parked();
    };

    go(&mut app, id_of(&lucerne));
    assert_eq!(
        app.route(),
        Route::BillsAndIncome,
        "the page is Bills & income"
    );
    assert_eq!(app.last("bills_loaded")["status"], "all");
    assert_eq!(app.form("payee"), "Lucerne Utilities");
    assert_eq!(app.focused().as_deref(), Some(lucerne.as_str()));
    let link = app.last("bills_edit_link");
    assert_eq!(link["opened"], true, "{link}");
    app.keys("escape");
    assert!(app.sheet().is_none(), "Esc closes the form");
    assert_eq!(app.focused().as_deref(), Some(lucerne.as_str()));
    // The link is spent: drawing again does not reopen the form.
    app.cx.update(|window, cx| window.draw(cx).clear(cx));
    app.cx.run_until_parked();
    assert!(app.sheet().is_none());

    // A paused schedule can have a late bill too.
    go(&mut app, id_of(&streaming));
    assert_eq!(app.form("payee"), "Example Streaming");
    app.keys("escape");

    // One that is not listed opens nothing.
    go(&mut app, "00000000-0000-4000-8000-00000000dead".into());
    assert!(app.sheet().is_none());
    let link = app.last("bills_edit_link");
    assert_eq!(link["listed"], false, "{link}");
}

/// The Ask popover's mode as the key that opened it (`a` asks, `c` has it change).
fn ask_kind(mode: purser_desktop::agent::api::Mode) -> AskKind {
    match mode {
        purser_desktop::agent::api::Mode::Change => AskKind::Change,
        _ => AskKind::Ask,
    }
}

/// B1: a payee starts at its column's left edge, not centred in it, and with the form's sheet
/// open the name column keeps its share of the row instead of giving way alone.
#[gpui::test]
fn a_payee_starts_at_the_left_and_keeps_its_share(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let key = app.key_of("Example Property Co");
    let leak = |s: String| -> &'static str { Box::leak(s.into_boxed_str()) };
    for width in [1600.0, 1100.0] {
        app.cx
            .simulate_resize(gpui::size(gpui::px(width), gpui::px(3200.0)));
        app.cx.run_until_parked();
        assert!(app.drawn(format!("bills-name-{key}")));
        let column = app
            .cx
            .debug_bounds(leak(format!("bills-name-{key}")))
            .unwrap();
        let name = app
            .cx
            .debug_bounds(leak(format!("bills-name-label-{key}")))
            .unwrap();
        assert!(
            name.left() - column.left() < gpui::px(2.0) && name.size.width < column.size.width,
            "the name at the column's left edge at {width}: {name:?} in {column:?}"
        );
    }
    app.keys("n");
    assert!(app.sheet().is_some(), "the form's sheet is open");
    let cells = app
        .cx
        .debug_bounds(leak(format!("bills-cells-{key}")))
        .unwrap();
    let name = app
        .cx
        .debug_bounds(leak(format!("bills-name-{key}")))
        .unwrap();
    assert!(
        name.size.width >= cells.size.width * 0.2,
        "the name keeps room beside the sheet: {name:?} of {cells:?}"
    );
}

/// The form's dates are date fields (issue #81, L78): words, typing, Enter moves on.
#[gpui::test]
fn the_forms_dates_are_date_fields(cx: &mut TestAppContext) {
    let mut app = open(cx);
    app.keys("n");
    assert!(app.sheet().is_some());
    assert!(!app.form("dtstart").is_empty(), "Starts from begins today");
    app.fill("bills-form-dtstart", "Jan 5 2027");
    // Enter reads the date and moves to the next control (§17.4).
    app.keys("enter");
    assert_eq!(app.form("dtstart"), "2027-01-05");
    app.choose("ends", "on");
    assert!(app.drawn("bills-form-ends_on"));
    app.fill("bills-form-ends_on", "12/31/27");
    // Ctrl+Enter's save reads a date still being typed; here the field is read as it is left.
    app.keys("tab");
    app.drawn("bills-sheet");
    let sheet = app.sheet().unwrap();
    let typed = app
        .cx
        .update(|_, cx| sheet.read(cx).date_now_for_test("ends_on", cx));
    assert_eq!(typed.as_deref(), Some("2027-12-31"));
}

#[gpui::test]
fn the_forms_payee_completes_from_the_ledger(cx: &mut TestAppContext) {
    // Server #1591: the payees of the schedule's account; the category is the person's.
    let mut app = open(cx);
    app.keys("j e");
    let target = app.form("target");
    app.fill("bills-form-payee", "cont");
    app.cx
        .executor()
        .advance_clock(purser_desktop::kit::payee_field::PAUSE);
    app.cx.run_until_parked();
    app.cx.update(|window, cx| window.draw(cx).clear(cx));
    assert!(app.drawn("payee-option-0"));
    app.keys("down enter");
    assert_eq!(app.form("payee"), "Contoso Coffee");
    assert_eq!(app.form("target"), target, "the category is not changed");
}

/// An occurrence and the form are named as the row they are opened from, never by the schedule's
/// stored name, which is the memo when it has one (purser#1609).
#[gpui::test]
fn occurrences_and_the_form_are_named_as_their_row(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let title = |app: &mut App| {
        let sheet = app.sheet().expect("the sheet is open");
        app.cx.update(|_, cx| sheet.read(cx).form.title())
    };
    let occurrence = |app: &mut App, key: &str| {
        app.menu_choose(key, "occurrences");
        app.keys("j a");
        let label = app.question().expect("asked about the occurrence").1;
        app.keys("escape");
        app.menu_choose(key, "occurrences");
        label
    };

    // A memo and no payee: the row reads by its category.
    let key = app.key_of("Lucerne Utilities");
    app.menu_choose(&key, "edit");
    assert_eq!(title(&mut app), "Edit Lucerne Utilities");
    app.fill("bills-form-payee", "");
    app.fill("bills-form-memo", "Cedar plan");
    app.keys("ctrl-enter");
    assert_eq!(app.last("bills_saved")["ok"], true);
    assert_eq!(app.key_of("Power"), key);
    assert_eq!(
        occurrence(&mut app, &key),
        "Scheduled item · Power · Dec 18, 2026"
    );
    app.menu_choose(&key, "edit");
    assert_eq!(title(&mut app), "Edit Power");
    app.keys("escape");

    // A transfer, from each of its sides.
    for who in [
        "Transfer to Northwind Rewards Card",
        "Transfer from Everyday Checking",
    ] {
        let key = app.key_of(who);
        assert_eq!(
            occurrence(&mut app, &key),
            format!("Scheduled item · {who} · Dec 25, 2026")
        );
        app.menu_choose(&key, "edit");
        assert_eq!(title(&mut app), format!("Edit {who}"));
        app.keys("escape");
    }
}
