//! In-process walkthroughs of the Accounts list (issue #12) on synthetic data, through GPUI's
//! test platform: keyboard only, then pointer only. The synthetic accounts span both
//! investment groups and include a hidden and a closed account. The desktop suite repeats the
//! essentials on real desktops through the accessibility tree.
//!
//! The list's items on synthetic data, all groups open:
//! 0 Banking · 1 Everyday Checking · 2 Rainy Day Savings · 3 Credit cards · 4 Northwind Rewards
//! Card · 5 Investments · 6 Brokerage · 7 Contoso Brokerage · 8 Retirement · 9 Fabrikam Roth IRA
//! · 10 Property · 11 Family Car.

use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext};
use gpui_component::Root;
use purser_desktop::commands;
use purser_desktop::config::{Config, StartPage};
use purser_desktop::nav::Route;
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
        "purser-accounts-test-{}-{}.jsonl",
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
        start: Some(StartPage::Route(Route::Accounts)),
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

    fn click(&mut self, selector: &'static str) {
        let b = self
            .cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("nothing drawn as {selector:?}"));
        self.cx.simulate_click(b.center(), Modifiers::none());
        self.cx.run_until_parked();
    }

    /// Click the sidebar's entry `ix` (its debug selector is `nav-<ix>`).
    fn click_nav(&mut self, ix: usize) {
        let selector: &'static str = Box::leak(format!("nav-{ix}").into_boxed_str());
        self.click(selector);
    }

    fn drawn(&mut self, selector: &'static str) -> bool {
        self.cx.debug_bounds(selector).is_some()
    }

    fn route(&mut self) -> Route {
        let shell = self.shell.clone();
        self.cx.update(|_, cx| shell.read(cx).route(cx))
    }

    fn page_focused(&mut self) -> bool {
        let shell = self.shell.clone();
        self.cx
            .update(|window, cx| shell.read(cx).page_focus(cx).contains_focused(window, cx))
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
fn the_list_has_the_webs_groups_subgroups_and_exact_subtotals(cx: &mut TestAppContext) {
    let app = open(cx);
    let loaded = app.last("accounts_loaded");
    assert_eq!(loaded["accounts"], 6, "hidden and closed are left out");
    let groups: Vec<(String, u64, String)> = loaded["groups"]
        .as_array()
        .unwrap()
        .iter()
        .map(|g| {
            (
                g["key"].as_str().unwrap().into(),
                g["count"].as_u64().unwrap(),
                g["subtotal"].as_str().unwrap().into(),
            )
        })
        .collect();
    assert_eq!(
        groups,
        [
            ("banking".into(), 2, "16710.55".into()),
            ("credit_cards".into(), 1, "-845.12".into()),
            ("investments".into(), 2, "99272.15".into()),
            ("property".into(), 1, "18000".into()),
        ]
    );
    let subs = &loaded["groups"][2]["subgroups"];
    assert_eq!(subs[0]["key"], "brokerage");
    assert_eq!(subs[0]["subtotal"], "38021.4");
    assert_eq!(subs[1]["key"], "retirement");
    assert_eq!(subs[1]["subtotal"], "61250.75");
    assert_eq!(loaded["sync_now"], true);
}

#[gpui::test]
fn keyboard_only_walkthrough(cx: &mut TestAppContext) {
    let mut app = open(cx);
    assert_eq!(app.route(), Route::Accounts);
    assert!(app.page_focused());

    // The focused account is the agent's anchor; a subtotal is a figure.
    app.keys("j a");
    assert_eq!(
        app.question(),
        Some((AskKind::Ask, "Account · Everyday Checking".into()))
    );
    app.keys("escape j j j j j j j c");
    assert_eq!(
        app.question(),
        Some((
            AskKind::Change,
            "Accounts: Investments, Retirement, $61,250.75".into()
        ))
    );

    // Enter on a group header folds it, and again unfolds it; the focus stays on the header.
    app.keys("escape home enter");
    assert_eq!(
        app.last("accounts_group"),
        serde_json::json!({"group": "banking", "open": false})
    );
    // Folded, the next item is the next group's header.
    app.keys("j a");
    assert!(
        app.question()
            .unwrap()
            .1
            .starts_with("Accounts: Credit cards, 1 account"),
        "{:?}",
        app.question()
    );
    app.keys("escape k enter");
    assert_eq!(app.last("accounts_group")["open"], true);

    // Sync now from the palette: one synthetic connection, nothing new.
    app.keys("ctrl-k");
    app.type_text("sync now");
    app.keys("enter");
    assert_eq!(
        app.last("sync_now")["result"],
        "No new transactions · 1 connection synced"
    );

    // End goes to the last account; Enter opens its page.
    app.keys("end enter");
    assert!(
        matches!(app.route(), Route::Account { ref name, .. } if name == "Family Car"),
        "{:?}",
        app.route()
    );
}

#[gpui::test]
fn pointer_only_walkthrough(cx: &mut TestAppContext) {
    let mut app = open(cx);

    // Show hidden, then Show closed: each reads again, each account in its own type's group.
    app.click("show-hidden");
    let loaded = app.last("accounts_loaded");
    assert_eq!(loaded["show_hidden"], true);
    assert_eq!(loaded["accounts"], 7);
    assert_eq!(loaded["groups"][0]["subtotal"], "16722.55");
    app.click("show-closed");
    let loaded = app.last("accounts_loaded");
    assert_eq!(loaded["accounts"], 8);
    assert_eq!(loaded["groups"][0]["count"], 4);
    assert_eq!(loaded["groups"][0]["subtotal"], "16722.8");
    app.click("show-hidden");
    assert_eq!(app.last("accounts_loaded")["accounts"], 7);

    // A click on a group header folds it.
    app.click("page-item-0");
    assert_eq!(app.last("accounts_group")["open"], false);
    app.click("page-item-0");
    assert_eq!(app.last("accounts_group")["open"], true);

    // The page's own Sync now button.
    assert!(app.drawn("page-sync-now"));
    app.click("page-sync-now");
    assert_eq!(
        app.last("sync_now")["result"],
        "No new transactions · 1 connection synced"
    );

    // A click on an account opens its page.
    app.click("page-item-1");
    assert!(matches!(app.route(), Route::Account { ref name, .. } if name == "Everyday Checking"));
}

#[gpui::test]
fn the_agent_bar_asks_about_a_clicked_account_and_pick_mode_takes_the_next(
    cx: &mut TestAppContext,
) {
    let mut app = open(cx);
    // Pick mode with the focus away from the list: the account opened next is the anchor
    // instead of opening its page.
    app.click("sidebar-search");
    app.click("agent-change");
    app.click("page-item-4");
    assert_eq!(app.route(), Route::Accounts);
    assert_eq!(
        app.question(),
        Some((AskKind::Change, "Account · Northwind Rewards Card".into()))
    );
}

#[gpui::test]
fn the_sidebar_has_investments_sub_headings_with_subtotals(cx: &mut TestAppContext) {
    use purser_desktop::shell::sidebar::NavItem;
    let mut app = open(cx);
    let shell = app.shell.clone();
    let sidebar = shell.read_with(app.cx, |s, _| s.sidebar().clone());
    let items = app.cx.update(|_, cx| sidebar.read(cx).items(cx));
    let here = Route::Accounts;
    let labels: Vec<String> = items
        .iter()
        .map(|i| i.accessible_label(&here, None))
        .collect();
    let at = |prefix: &str| {
        labels
            .iter()
            .position(|l| l.starts_with(prefix))
            .unwrap_or_else(|| panic!("{prefix} missing: {labels:?}"))
    };
    let inv = at("Investments, $99,272.15");
    assert_eq!(labels[inv + 1], "Brokerage, $38,021.40");
    assert!(labels[inv + 2].starts_with("Contoso Brokerage"));
    assert_eq!(labels[inv + 3], "Retirement, $61,250.75");
    assert!(labels[inv + 4].starts_with("Fabrikam Roth IRA"));
    assert!(matches!(items[inv + 1], NavItem::Subgroup { .. }));
    // Enter on a sub-heading neither navigates nor folds.
    let before = items.len();
    app.click_nav(inv + 1);
    assert_eq!(app.route(), Route::Accounts);
    assert_eq!(
        app.cx.update(|_, cx| sidebar.read(cx).items(cx).len()),
        before
    );
}

/// Favorites first in the sidebar, each with its star and "Favorite" in its spoken name; the
/// palette, where an account is picked, keeps the server's order (server #1580).
#[gpui::test]
fn the_sidebar_lists_favorites_first_and_the_palette_does_not(cx: &mut TestAppContext) {
    use purser_desktop::model::{group_accounts, synthetic_accounts};
    let mut app = open(cx);
    let shell = app.shell.clone();
    let sidebar = shell.read_with(app.cx, |s, _| s.sidebar().clone());
    let state = shell.read_with(app.cx, |s, _| s.state().clone());
    let labels = |app: &mut App| -> Vec<String> {
        app.cx.update(|_, cx| {
            let items = sidebar.read(cx).items(cx);
            items
                .iter()
                .map(|i| i.accessible_label(&Route::Overview, None))
                .collect()
        })
    };
    let before = labels(&mut app);
    let first = before
        .iter()
        .position(|l| l.starts_with("Everyday Checking"))
        .unwrap();
    assert!(before[first + 1].starts_with("Rainy Day Savings"));
    let mut accounts = synthetic_accounts();
    for a in &mut accounts {
        a.favorite = a.name == "Rainy Day Savings";
    }
    state.update(app.cx, |s, cx| {
        s.session.groups = group_accounts(&accounts);
        cx.notify();
    });
    app.cx.run_until_parked();
    let after = labels(&mut app);
    assert_eq!(after[first], "Favorite, Rainy Day Savings, $12,500.00");
    assert!(after[first + 1].starts_with("Everyday Checking"));
    assert_eq!(after.len(), before.len());
    assert_eq!(after[first + 2..], before[first + 2..]);
    let star =
        |ix: usize| -> &'static str { Box::leak(format!("nav-favorite-{ix}").into_boxed_str()) };
    assert!(app.drawn(star(first)));
    assert!(!app.drawn(star(first + 1)));
    // A click opens the account drawn there, and the selection stays on it when it stops being
    // a favorite and moves down.
    app.click_nav(first);
    assert_eq!(app.route().title(), "Rainy Day Savings");
    state.update(app.cx, |s, cx| {
        s.session.groups = group_accounts(&synthetic_accounts());
        cx.notify();
    });
    app.cx.run_until_parked();
    assert_eq!(labels(&mut app), before);
    let nav = sidebar.read_with(app.cx, |s, _| s.nav_focus().clone());
    app.cx.update(|w, cx| w.focus(&nav, cx));
    app.keys("k enter");
    assert_eq!(app.route().title(), "Everyday Checking");
    let names: Vec<String> = state.read_with(app.cx, |s, _| {
        s.session.all_accounts().map(|a| a.name.clone()).collect()
    });
    assert_eq!(names[..2], ["Everyday Checking", "Rainy Day Savings"]);
}

/// The Ask popover's mode as the key that opened it (`a` asks, `c` has it change).
fn ask_kind(mode: purser_desktop::agent::api::Mode) -> AskKind {
    match mode {
        purser_desktop::agent::api::Mode::Change => AskKind::Change,
        _ => AskKind::Ask,
    }
}
