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
    app.click("bills-form-advanced");
    app.choose("payee_match", "contains");
    app.fill("bills-form-payee_match_text", "LUCERNE UTIL");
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
    assert!(app.drawn("bills-evidence-saved"));
    // Chosen again, it closes the form.
    app.menu_choose(&last, "evidence");
    assert!(!app.drawn("bills-evidence-form"));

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
