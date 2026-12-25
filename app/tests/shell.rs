//! In-process walkthroughs of the shell on synthetic data, through GPUI's test platform: one
//! keyboard-only, one pointer-only, and the command palette. The desktop suite repeats the
//! essentials on real desktops through the accessibility tree (tests/desktop).

use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext};
use gpui_component::Root;
use purser_desktop::agent::api::Mode;
use purser_desktop::appearance::{self, Appearance};
use purser_desktop::commands;
use purser_desktop::config::Config;
use purser_desktop::connect::Step;
use purser_desktop::desktop::ThemeEvent;
use purser_desktop::model::Connection;
use purser_desktop::nav::Route;
use purser_desktop::shell::agent_panel::{self, AskKind};
use purser_desktop::shell::palette::Entries;
use purser_desktop::shell::{self, Shell};
use purser_desktop::theme::{self, Rgb};
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

struct App<'a> {
    shell: Entity<Shell>,
    cx: &'a mut VisualTestContext,
    report: PathBuf,
}

fn open(cx: &mut TestAppContext) -> App<'_> {
    open_with(cx, true)
}

/// The app on synthetic data, or (`synthetic` false) with no server paired: the Connect screen.
fn open_with(cx: &mut TestAppContext, synthetic: bool) -> App<'_> {
    let report = std::env::temp_dir().join(format!(
        "purser-shell-test-{}-{}.jsonl",
        std::process::id(),
        rand_suffix()
    ));
    let _ = std::fs::remove_file(&report);
    cx.update(|cx| {
        gpui_component::init(cx);
        let bindings = commands::key_bindings(cx);
        cx.bind_keys(bindings);
    });
    let slot: Rc<RefCell<Option<Entity<Shell>>>> = Rc::default();
    let config = Config {
        synthetic,
        memory_secrets: true,
        synthetic_rows: 40,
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
    vcx.run_until_parked();
    let shell = slot.borrow().clone().expect("shell built");
    // The synthetic server's agent has been heard from, so the agent tools ask (they open the
    // connect steps before any agent was ever connected; app/tests/agent.rs covers that).
    shell.update(vcx, |s, cx| s.connect_synthetic_agent(cx));
    vcx.run_until_parked();
    App {
        shell,
        cx: vcx,
        report,
    }
}

/// A selector built at run time (the test context takes `&'static str`).
fn leak(s: String) -> &'static str {
    Box::leak(s.into_boxed_str())
}

fn rand_suffix() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    N.fetch_add(1, Ordering::Relaxed)
        ^ std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0)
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

    fn route(&mut self) -> Route {
        let shell = self.shell.clone();
        self.cx.update(|_, cx| shell.read(cx).route(cx))
    }

    fn page_focused(&mut self) -> bool {
        let shell = self.shell.clone();
        self.cx
            .update(|window, cx| shell.read(cx).page_focus(cx).contains_focused(window, cx))
    }

    /// The open Ask popover's mode and its first chip.
    fn question(&mut self) -> Option<(Mode, String)> {
        let shell = self.shell.clone();
        self.cx.update(|_, cx| shell.read(cx).question(cx))
    }

    fn picking(&mut self) -> Option<AskKind> {
        self.cx.update(|_, cx| agent_panel::picking(cx))
    }

    fn panel_open(&mut self) -> bool {
        let shell = self.shell.clone();
        self.cx.update(|_, cx| shell.read(cx).agent().read(cx).open)
    }

    fn palette(&mut self) -> Option<Entries> {
        let shell = self.shell.clone();
        self.cx.update(|_, cx| shell.read(cx).palette_entries(cx))
    }

    fn keys_open(&mut self) -> bool {
        let shell = self.shell.clone();
        self.cx.update(|_, cx| shell.read(cx).keys_open())
    }

    /// The Bills & income rows' keys, in order (the page must be shown).
    fn bills_rows(&mut self) -> Vec<String> {
        let shell = self.shell.clone();
        self.cx.update(|_, cx| {
            let view = shell.read(cx).page_view();
            let page = view
                .downcast::<purser_desktop::pages::bills::BillsPage>()
                .expect("the Bills & income page");
            page.read(cx)
                .row_names()
                .into_iter()
                .map(|(k, _)| k)
                .collect()
        })
    }

    /// The app's events of one kind, from its report.
    fn events(&self, kind: &str) -> Vec<serde_json::Value> {
        std::fs::read_to_string(&self.report)
            .unwrap_or_default()
            .lines()
            .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
            .filter(|e| e["event"] == kind)
            .map(|e| e["data"].clone())
            .collect()
    }
}

impl Drop for App<'_> {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.report);
    }
}

#[gpui::test]
fn keyboard_only_walkthrough(cx: &mut TestAppContext) {
    let mut app = open(cx);
    // The app opens on Overview with the page focused (its first part, the Net worth chart).
    assert_eq!(app.route(), Route::Overview);
    assert!(app.page_focused());

    // j/k move, a asks about the focused item (L5): the Ask popover opens on it.
    app.keys("j j k j");
    app.keys("a");
    assert_eq!(
        app.question(),
        Some((
            Mode::Question,
            "Net worth: Dec 13, 2026 (today), Net worth $201,046.39".into()
        ))
    );
    // Esc closes the popover and the focus goes back to the item.
    app.keys("escape");
    assert_eq!(app.question(), None);
    assert!(app.page_focused());

    // Ctrl+. hides the panel (the focus stays on the page) and shows it again.
    app.keys("ctrl-.");
    assert!(!app.panel_open());
    assert!(app.page_focused());
    app.keys("c");
    assert_eq!(
        app.question(),
        Some((
            Mode::Change,
            "Net worth: Dec 13, 2026 (today), Net worth $201,046.39".into()
        ))
    );
    app.keys("escape");
    // p asks about the page itself.
    app.keys("p");
    assert_eq!(app.question(), Some((Mode::Question, "Overview".into())));
    app.keys("escape ctrl-.");
    assert!(app.panel_open());

    // With nothing focused on the page, a enters pick mode; Esc cancels it.
    assert!(!app.page_focused(), "the shown panel has the focus");
    app.keys("a");
    assert_eq!(app.picking(), Some(AskKind::Ask));
    app.keys("escape");
    assert_eq!(app.picking(), None);
    // Pick mode, then the person moves to the page and opens an item: that item is the anchor.
    app.keys("c ctrl-.");
    assert!(app.page_focused());
    app.keys("k k enter");
    assert_eq!(app.picking(), None);
    let (mode, label) = app.question().expect("asked about the opened day");
    assert_eq!(mode, Mode::Change);
    assert!(
        label.starts_with("Net worth: ")
            && label != "Net worth: Dec 13, 2026 (today), Net worth $201,046.39",
        "{label}"
    );
    app.keys("escape ctrl-.");

    // Ctrl+K, type, Enter: the palette goes to a page.
    app.keys("ctrl-k");
    assert!(app.palette().is_some());
    app.type_text("bills");
    app.keys("enter");
    assert!(app.palette().is_none());
    assert_eq!(app.route(), Route::BillsAndIncome);
    assert!(app.page_focused());

    // n is this page's "New scheduled transaction": the form's sheet; Esc closes it.
    app.keys("n");
    assert_eq!(app.events("bills_sheet").last().unwrap()["open"], "new");
    app.keys("escape");
    assert!(app.events("bills_sheet").last().unwrap()["open"].is_null());
    assert!(app.page_focused());
    // On Overview, n is not a page command: nothing happens to the page.
    app.keys("ctrl-k");
    app.type_text("overview");
    app.keys("enter");
    app.keys("n");
    assert!(app.events("page_command").is_empty());
    assert_eq!(
        app.events("command_unavailable").last().unwrap()["command"],
        "AddItem"
    );

    // ? lists every key; Esc closes it and the focus comes back.
    app.keys("?");
    assert!(app.keys_open());
    app.keys("j j escape");
    assert!(!app.keys_open());
    assert!(app.page_focused());

    // / goes to "Search every account"; letters typed there are text, not commands.
    app.keys("/");
    assert!(!app.page_focused());
    app.type_text("coffee a c p n");
    app.keys("enter");
    assert_eq!(
        app.route(),
        Route::Search {
            query: "coffee a c p n".into()
        }
    );
    assert_eq!(app.picking(), None, "a typed into search did not ask");

    // An account by name from the palette; its register rows are the anchor.
    app.keys("ctrl-k");
    app.type_text("everyday");
    app.keys("enter");
    assert!(matches!(app.route(), Route::Account { ref name, .. } if name == "Everyday Checking"));
    app.keys("j a");
    let (mode, label) = app.question().unwrap();
    assert_eq!(mode, Mode::Question);
    assert!(
        label.starts_with("Transaction · "),
        "a register row's anchor chip: {label}"
    );
    app.keys("escape");
    assert!(app.page_focused());
}

#[gpui::test]
fn tab_and_shift_tab_reach_every_region(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let shell = app.shell.clone();
    let sidebar = shell.read_with(app.cx, |s, _| s.sidebar().clone());
    let agent = shell.read_with(app.cx, |s, _| s.agent().clone());
    for key in ["tab", "shift-tab"] {
        let (mut nav, mut panel, mut back) = (false, false, false);
        for _ in 0..60 {
            app.keys(key);
            nav |= app
                .cx
                .update(|w, cx| sidebar.read(cx).nav_focus().contains_focused(w, cx));
            panel |= app.cx.update(|w, cx| {
                gpui::Focusable::focus_handle(agent.read(cx), cx).contains_focused(w, cx)
            });
            if app.page_focused() {
                back = true;
                break;
            }
        }
        assert!(
            nav && panel && back,
            "{key}: sidebar {nav}, panel {panel}, page again {back}"
        );
    }
}

/// Issue #34 (L45): the sidebar is 20rem wide from an 80rem (1280px) window, 18rem from 75rem
/// (1200px; the suite's 1260px GNOME window) and 16rem below, so a narrow window's page does not
/// lose width (#32).
#[gpui::test]
fn the_sidebar_width_follows_the_window(cx: &mut TestAppContext) {
    use purser_desktop::shell::sidebar::{MEDIUM, NARROW, WIDE, width_for};
    assert_eq!(WIDE, gpui::rems(20.0), "the owner's choice (L45)");
    assert_eq!(MEDIUM, gpui::rems(18.0));
    assert_eq!(
        NARROW,
        gpui::rems(16.0),
        "narrow windows keep their width (#32)"
    );
    assert_eq!(width_for(gpui::rems(80.0)), WIDE);
    assert_eq!(width_for(gpui::rems(79.9)), MEDIUM);
    assert_eq!(width_for(gpui::rems(75.0)), MEDIUM);
    assert_eq!(width_for(gpui::rems(74.9)), NARROW);
    let app = open(cx);
    for (width, want) in [
        (1600.0, WIDE),
        (1280.0, WIDE),
        (1260.0, MEDIUM),
        (1200.0, MEDIUM),
        (900.0, NARROW),
    ] {
        app.cx
            .simulate_resize(gpui::size(gpui::px(width), gpui::px(700.0)));
        app.cx.run_until_parked();
        let rem = app.cx.update(|w, _| w.rem_size());
        let drawn = app
            .cx
            .debug_bounds("sidebar")
            .expect("the sidebar")
            .size
            .width;
        assert_eq!(drawn, rem * want.0, "a {width}px window");
    }
}

/// Issue #51 (L54): every group heading but the first under "All accounts" starts 1rem below the
/// row before it, under a 1px line; the first keeps its 6px. A negative subtotal is marked so it
/// keeps the negative colour.
#[gpui::test]
fn group_headings_are_set_off_from_the_group_before(cx: &mut TestAppContext) {
    use purser_desktop::shell::sidebar::NavItem;
    let app = open(cx);
    app.cx
        .simulate_resize(gpui::size(gpui::px(1600.0), gpui::px(1600.0)));
    app.cx.run_until_parked();
    let shell = app.shell.clone();
    let sidebar = shell.read_with(app.cx, |s, _| s.sidebar().clone());
    let items = app.cx.update(|_, cx| sidebar.read(cx).items(cx));
    let all = items
        .iter()
        .position(|i| *i == NavItem::AllAccounts)
        .expect("All accounts");
    let groups: Vec<usize> = (0..items.len())
        .filter(|&ix| matches!(items[ix], NavItem::Group { .. }))
        .collect();
    assert!(groups.len() >= 3, "the synthetic data has several groups");
    assert_eq!(groups[0], all + 1, "the first group follows All accounts");
    for ix in 0..items.len() {
        assert_eq!(
            NavItem::starts_section(&items, ix),
            groups.contains(&ix) && ix != groups[0],
            "entry {ix}: {:?}",
            items[ix]
        );
    }
    let rem = app.cx.update(|w, _| w.rem_size());
    let mut bounds = |ix: usize| {
        let selector: &'static str = format!("nav-{ix}").leak();
        app.cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("nothing drawn as {selector}"))
    };
    let gap = gpui::px(2.0);
    let above = |b: &mut dyn FnMut(usize) -> gpui::Bounds<gpui::Pixels>, ix: usize| {
        b(ix).top() - b(ix - 1).bottom()
    };
    assert_eq!(
        above(&mut bounds, groups[0]),
        gap + rem * 0.375,
        "the first group keeps its spacing, no line"
    );
    for &ix in &groups[1..] {
        assert_eq!(
            above(&mut bounds, ix),
            gap + rem * 1.0 + gpui::px(1.0),
            "group {ix}: 1rem, then a 1px line, above its heading"
        );
        assert_eq!(
            bounds(ix).size.height,
            rem * 1.75,
            "the heading's height is unchanged"
        );
    }
    let card = items
        .iter()
        .find_map(|i| match i {
            NavItem::Group {
                key: "credit_cards",
                negative,
                ..
            } => Some(*negative),
            _ => None,
        })
        .expect("Credit cards");
    assert!(card, "Credit cards' subtotal is negative");
    assert!(
        items.iter().any(|i| matches!(
            i,
            NavItem::Group {
                negative: false,
                ..
            }
        )),
        "Banking's is not"
    );
}

#[gpui::test]
fn pointer_only_walkthrough(cx: &mut TestAppContext) {
    let mut app = open(cx);
    // Sidebar: Bills & income (the third entry).
    app.click("nav-2");
    assert_eq!(app.route(), Route::BillsAndIncome);
    // The page's own button for n opens the form's sheet; its Cancel closes it.
    app.click("page-add");
    assert_eq!(app.events("bills_sheet").last().unwrap()["open"], "new");
    app.click("bills-form-cancel");
    assert!(app.events("bills_sheet").last().unwrap()["open"].is_null());

    // A clicked row has the focus, so the agent bar's Ask asks about it (L5).
    let rows = app.bills_rows();
    app.click(leak(format!("bills-cells-{}", rows[1])));
    app.click("agent-ask");
    assert_eq!(
        app.question(),
        Some((Mode::Question, "Scheduled item · Lucerne Utilities".into()))
    );
    // The popover's Cancel closes it.
    app.click("ask-cancel");
    assert_eq!(app.question(), None);
    // With the focus elsewhere (the search field), Have it change enters pick mode, and the
    // row clicked next is the anchor.
    app.click("sidebar-search");
    assert!(!app.page_focused());
    app.click("agent-change");
    assert_eq!(app.picking(), Some(AskKind::Change));
    app.click(leak(format!("bills-cells-{}", rows[3])));
    assert_eq!(app.picking(), None);
    assert_eq!(
        app.question(),
        Some((Mode::Change, "Scheduled item · Example Property Co".into()))
    );
    app.click("ask-cancel");
    app.click("agent-page");
    assert_eq!(
        app.question(),
        Some((Mode::Question, "Bills & income".into()))
    );
    app.click("ask-cancel");

    // The panel's Close, then the agent bar's button to show it again.
    app.click("agent-panel-close");
    assert!(!app.panel_open());
    app.click("agent-panel-toggle");
    assert!(app.panel_open());

    // The Commands button opens the palette; a click outside closes it.
    app.click("open-palette");
    assert!(app.palette().is_some());
    app.click("nav-0");
    assert!(
        app.palette().is_none(),
        "a click outside the palette closes it"
    );
    app.click("open-palette");
    app.click("palette-close");
    assert!(app.palette().is_none(), "and so does its Close button");

    // All keys from the status line, closed with its button.
    app.click("show-keys");
    assert!(app.keys_open());
    app.click("keys-close");
    assert!(!app.keys_open());

    // A group header folds its accounts; an account opens its page.
    let nav = |offset: usize| -> &'static str {
        Box::leak(format!("nav-{}", Route::SECTIONS.len() + offset).into_boxed_str())
    };
    app.click(nav(0)); // All accounts
    assert_eq!(app.route(), Route::Accounts);
    app.click("page-item-1"); // Banking's header, then its first account
    assert!(matches!(app.route(), Route::Account { ref name, .. } if name == "Everyday Checking"));
    let shell = app.shell.clone();
    let count = |app: &mut App| {
        let sidebar = shell.read_with(app.cx, |s, _| s.sidebar().clone());
        app.cx.update(|_, cx| sidebar.read(cx).items(cx).len())
    };
    let before = count(&mut app);
    app.click(nav(1)); // Banking
    assert_eq!(
        count(&mut app),
        before - 2,
        "Banking folded its two accounts"
    );
    app.click(nav(1));
    assert_eq!(count(&mut app), before);

    // Sign out, from the account row's menu: the session's accounts go, and so does the
    // account page.
    app.click("sidebar-user");
    app.click("menu-sign-out");
    let shell = app.shell.clone();
    let connection = app
        .cx
        .update(|_, cx| shell.read(cx).state().read(cx).session.connection.clone());
    assert!(matches!(connection, Connection::NotConnected(_)));
    assert_eq!(app.route(), Route::Overview);
    assert_eq!(app.events("signed_out").len(), 1);
}

#[gpui::test]
fn palette_lists_shared_commands_for_the_page(cx: &mut TestAppContext) {
    let mut app = open(cx);
    app.keys("ctrl-k");
    let names: Vec<String> = app
        .palette()
        .unwrap()
        .names()
        .into_iter()
        .map(String::from)
        .collect();
    for want in [
        "Overview",
        "Needs attention",
        "Bills & income",
        "Accounts",
        "Transactions",
        "Spending",
        "Investments",
        "Budgets",
        "Everyday Checking",
        "Ask Agent",
        "Have Agent change…",
        "Ask about this page",
        "Show or hide the agent panel",
        "Sync now",
        "All keys",
        "Sign out",
    ] {
        assert!(names.iter().any(|n| n == want), "{want} missing: {names:?}");
    }
    assert!(
        !names
            .iter()
            .any(|n| n == "Add transaction" || n == "New scheduled transaction"),
        "Overview has no n command"
    );
    // Esc closes it; the focus returns to the page item it came from.
    app.keys("escape");
    assert!(app.palette().is_none());
    assert!(app.page_focused());
}

#[gpui::test]
fn palette_commands_run_where_the_focus_was(cx: &mut TestAppContext) {
    let mut app = open(cx);
    // A page command chosen in the palette reaches the page: the Overview's Sync now.
    app.keys("ctrl-k");
    app.type_text("sync");
    app.keys("enter");
    assert!(
        app.events("sync_now").iter().any(|e| e["started"] == true),
        "Sync now ran"
    );
    // An agent command anchors on the item focused before the palette opened.
    app.keys("j j j ctrl-k");
    app.type_text("ask agent");
    app.keys("enter");
    assert_eq!(
        app.question(),
        Some((
            Mode::Question,
            "Net worth: Dec 13, 2026 (today), Net worth $201,046.39".into()
        ))
    );
    app.keys("escape");
    // The palette's own entries change with the page.
    app.keys("ctrl-k");
    app.type_text("bills");
    app.keys("enter");
    app.keys("ctrl-k");
    let names = app.palette().unwrap().names().join("|");
    assert!(names.contains("New scheduled transaction"));
    assert!(!names.contains("Sync now"));
    app.keys("escape");
    // "All keys" from the palette.
    app.keys("ctrl-k");
    app.type_text("all keys");
    app.keys("enter");
    assert!(app.keys_open());
}

#[gpui::test]
fn the_palette_list_is_built_from_the_registry(cx: &mut TestAppContext) {
    let _ = cx;
    let accounts = vec![("a1".to_string(), "Everyday Checking".to_string())];
    let e = Entries::build(
        "Ledger",
        &[commands::CommandId::AddItem],
        Some("Add transaction"),
        &accounts,
    );
    let names = e.names();
    assert!(names.contains(&"Ask Ledger"));
    assert!(names.contains(&"Add transaction"));
    assert!(!names.contains(&"Sync now"));
    assert!(
        !names.contains(&"Command palette"),
        "the palette does not list itself"
    );
    let unique: std::collections::HashSet<_> = names.iter().collect();
    assert_eq!(unique.len(), names.len());
    // Go to: the pages, Accounts, Search and the accounts first, Settings' sections last (L112).
    let at = |name: &str| names.iter().position(|n| *n == name).expect("listed");
    let first = [
        "Settings",
        "Accounts",
        "Search…",
        "Everyday Checking",
        "Add account…",
        "Settings › Connections",
    ];
    assert!(first.map(at).is_sorted(), "{names:?}");
    assert!(
        at("Search…") < 11,
        "in view when the palette opens: {names:?}"
    );
}

#[gpui::test]
fn desktop_theme_events_restyle_the_app(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let source = |app: &mut App| {
        app.cx
            .update(|_, cx| Appearance::global(cx).theme.source.to_string())
    };
    assert!(source(&mut app).starts_with("fallback"));
    // The portal's scheme and accent.
    let purple = Rgb::parse_hex("#9141ac").unwrap();
    app.cx.update(|_, cx| {
        appearance::on_event(
            ThemeEvent::Portal {
                dark: Some(true),
                accent: Some(purple),
            },
            cx,
        )
    });
    assert_eq!(source(&mut app), "portal dark accent #9141ac");
    let primary = app
        .cx
        .update(|_, cx| gpui_component::Theme::global(cx).colors.primary);
    let expected = app
        .cx
        .update(|_, cx| appearance::hsla(Appearance::global(cx).theme.tokens.accent));
    assert_eq!(
        primary, expected,
        "gpui-component widgets follow the tokens"
    );
    // Omarchy wins over the portal, and its going away falls back to the portal.
    let omarchy = theme::from_omarchy(
        include_str!("../../tests/desktop/fixtures/omarchy-themes/tokyo-night/colors.toml"),
        "tokyo-night",
    )
    .unwrap();
    app.cx
        .update(|_, cx| appearance::on_event(ThemeEvent::Omarchy(Ok(omarchy)), cx));
    assert_eq!(source(&mut app), "omarchy tokyo-night");
    assert!(
        app.cx
            .update(|_, cx| Appearance::global(cx).theme.monospace)
    );
    app.cx
        .update(|_, cx| appearance::on_event(ThemeEvent::NoOmarchy, cx));
    assert_eq!(source(&mut app), "portal dark accent #9141ac");
    let applied = app.events("theme_applied");
    assert!(applied.len() >= 3);
}

impl App<'_> {
    fn step(&mut self) -> Step {
        let shell = self.shell.clone();
        self.cx
            .update(|_, cx| shell.read(cx).state().read(cx).step.clone())
    }

    fn drawn(&mut self, selector: &'static str) -> bool {
        self.cx.debug_bounds(selector).is_some()
    }
}

#[gpui::test]
fn with_no_server_the_connect_screen_takes_the_window(cx: &mut TestAppContext) {
    let mut app = open_with(cx, false);
    assert_eq!(app.step(), Step::Link { error: None });
    assert!(app.drawn("connect-continue"));
    assert!(!app.drawn("sidebar-search"), "no pages before signing in");
    assert!(
        !app.drawn("sidebar-user"),
        "no account row before signing in"
    );

    // The palette and the page and agent keys do nothing here (the link field has the
    // focus, so `?` is text in it).
    app.keys("ctrl-k");
    assert!(app.palette().is_none());

    // Plain http:// is refused with the drawn message, from the keyboard.
    app.type_text("http://purser.example.com:8000");
    app.keys("enter");
    let Step::Link { error: Some(e) } = app.step() else {
        panic!("expected the refusal, got {:?}", app.step())
    };
    assert!(e.contains("HTTPS only"), "{e}");
    assert_eq!(app.events("link_refused").len(), 1);
    assert!(app.drawn("connect-continue"));
}

#[gpui::test]
fn a_link_goes_to_checking_and_esc_goes_back(cx: &mut TestAppContext) {
    // A server that accepts the connection and never answers keeps the step at Checking. The
    // attempt must also end inside this test: one that ends after it (the listener closed as the
    // test tears down, or the client's 10-second connect timeout on a slow runner while the
    // file's other tests still run) wakes GPUI's finished test scheduler from the network thread,
    // which aborts the whole test binary. So the test holds the connection, closes it once the
    // step is checked, and lets the attempt's answer arrive while it still runs.
    let silent = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = silent.local_addr().unwrap().port();
    let (close, closed) = std::sync::mpsc::channel::<()>();
    let (done, dropped) = std::sync::mpsc::channel::<()>();
    std::thread::spawn(move || {
        let conn = silent.accept();
        let _ = closed.recv();
        drop(conn);
        let _ = done.send(());
    });
    // The network thread's answer arrives on its own thread.
    cx.executor().allow_parking();
    let mut app = open_with(cx, false);
    app.type_text(&format!(
        "purser://connect?url=https://127.0.0.1:{port}&fp=sha256:0a884b91b463702c1ab29bbeb641c9896d9aa1a93bee2b60109919c4a5b90046",
    ));
    app.click("connect-continue");
    assert!(
        matches!(app.step(), Step::Checking { .. }),
        "{:?}",
        app.step()
    );
    let session = {
        let shell = app.shell.clone();
        app.cx
            .update(|_, cx| shell.read(cx).state().read(cx).session.clone())
    };
    assert_eq!(
        session.server.as_deref(),
        Some(format!("127.0.0.1:{port}").as_str())
    );
    assert_eq!(session.trust, Some(purser_desktop::model::Trust::PinnedCa));
    app.keys("escape");
    assert_eq!(app.step(), Step::Link { error: None });
    let steps: Vec<String> = app
        .events("connect_step")
        .iter()
        .map(|e| e["step"].as_str().unwrap_or("").to_string())
        .collect();
    assert_eq!(steps, ["link", "checking", "link"]);
    // End the attempt now: close the connection, then let its answer (ignored: Esc started
    // over) arrive while this test runs.
    let _ = close.send(());
    let _ = dropped.recv_timeout(std::time::Duration::from_secs(30));
    for _ in 0..20 {
        std::thread::sleep(std::time::Duration::from_millis(50));
        app.cx.run_until_parked();
    }
}

#[gpui::test]
fn copy_logs_puts_the_bug_report_on_the_clipboard(cx: &mut TestAppContext) {
    // Synthetic logs in a scratch state directory; only this test reads XDG_STATE_HOME.
    let state = std::env::temp_dir().join(format!("purser-copy-logs-{}", std::process::id()));
    let dir = state.join("purser/logs");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("purser.log"),
        "INFO started\nDEBUG GET /accounts Authorization: Bearer synthetic-token-123\n",
    )
    .unwrap();
    unsafe { std::env::set_var("XDG_STATE_HOME", &state) };

    let mut app = open(cx);
    app.keys("ctrl-k");
    app.type_text("copy logs");
    app.keys("enter");

    let copied = app
        .cx
        .update(|_, cx| cx.read_from_clipboard())
        .and_then(|item| item.text())
        .expect("text on the clipboard");
    assert!(
        copied.starts_with(&format!("Purser for Linux {}\n", env!("CARGO_PKG_VERSION"))),
        "{copied}"
    );
    assert!(copied.contains("INFO started"));
    assert!(copied.contains("Bearer [masked]"));
    assert!(!copied.contains("synthetic-token-123"));
    let event = app
        .events("logs_copied")
        .pop()
        .expect("a logs_copied event");
    assert_eq!(event["bytes"], copied.len());
    assert!(
        app.drawn("shell-notice"),
        "a notice over the page says the logs were copied"
    );
    // The notice goes by itself.
    app.cx
        .executor()
        .advance_clock(std::time::Duration::from_secs(7));
    app.cx.run_until_parked();
    assert!(!app.drawn("shell-notice"));
    std::fs::remove_dir_all(state).unwrap();
}
