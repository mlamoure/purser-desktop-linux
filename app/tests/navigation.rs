//! Getting around and feedback (issue #81, DESIGN.md §17.4, L80–L82): Back and Forward, the
//! page header, the palette's new commands and the standard desktop keys, the notices, the status
//! line, the sidebar's foot, About, and the Overview's checklist and row links. In-process, on
//! synthetic data, through GPUI's test platform.

use gpui::{
    Entity, Modifiers, MouseButton, NavigationDirection, TestAppContext, VisualTestContext,
};
use gpui_component::Root;
use purser_desktop::commands;
use purser_desktop::config::{Config, StartPage};
use purser_desktop::nav::Route;
use purser_desktop::overview::checklist::{self, Discovered, Reads};
use purser_desktop::pages::overview::OverviewPage;
use purser_desktop::shell::history::{Entry, History, LIMIT};
use purser_desktop::shell::status_line::{feeds_words, fitting};
use purser_desktop::shell::{self, Shell, sidebar};
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

struct App<'a> {
    shell: Entity<Shell>,
    cx: &'a mut VisualTestContext,
}

fn open(cx: &mut TestAppContext) -> App<'_> {
    open_with(cx, None, None)
}

fn open_in(cx: &mut TestAppContext, config_dir: Option<PathBuf>) -> App<'_> {
    open_with(cx, config_dir, None)
}

fn open_reporting(cx: &mut TestAppContext, report: PathBuf) -> App<'_> {
    open_with(cx, None, Some(report))
}

/// The app on synthetic data, its settings kept in `config_dir` and its events written to
/// `report` when given.
fn open_with(
    cx: &mut TestAppContext,
    config_dir: Option<PathBuf>,
    report: Option<PathBuf>,
) -> App<'_> {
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
        watch_desktop: false,
        start: Some(StartPage::Route(Route::Overview)),
        config_dir,
        report,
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
    App { shell, cx: vcx }
}

impl App<'_> {
    fn keys(&mut self, keys: &str) {
        self.cx.simulate_keystrokes(keys);
        self.cx.run_until_parked();
    }

    fn go(&mut self, route: Route) {
        self.cx.update(|w, cx| shell::navigate(route, w, cx));
        self.cx.run_until_parked();
    }

    fn route(&mut self) -> Route {
        let shell = self.shell.clone();
        self.cx.update(|_, cx| shell.read(cx).route(cx))
    }

    fn drawn(&mut self, selector: &'static str) -> bool {
        self.cx.update(|window, cx| window.draw(cx).clear(cx));
        self.cx.debug_bounds(selector).is_some()
    }

    /// Click an element's centre, scrolling with the wheel until it is on screen.
    fn click(&mut self, selector: &'static str) {
        for _ in 0..20 {
            self.cx.update(|window, cx| window.draw(cx).clear(cx));
            let b = self
                .cx
                .debug_bounds(selector)
                .unwrap_or_else(|| panic!("nothing drawn as {selector:?}"));
            let height = self.cx.update(|window, _| window.viewport_size().height);
            let y = b.center().y;
            if y > gpui::px(0.) && y < height {
                self.cx.simulate_click(b.center(), Modifiers::none());
                self.cx.run_until_parked();
                return;
            }
            self.cx.simulate_event(gpui::ScrollEvent {
                position: gpui::point(b.center().x, height / 2.),
                delta: gpui::ScrollDelta::Pixels(gpui::point(gpui::px(0.), height / 2. - y)),
                ..Default::default()
            });
            self.cx.run_until_parked();
        }
        panic!("{selector:?} never came on screen");
    }

    fn account_menu_open(&mut self) -> bool {
        let shell = self.shell.clone();
        self.cx
            .update(|_, cx| shell.read(cx).sidebar().read(cx).account_menu_open())
    }

    /// A key pressed and released: a focused button acts when the key comes up.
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

    fn focus_account_row(&mut self) {
        let shell = self.shell.clone();
        self.cx.update(|window, cx| {
            let focus = shell.read(cx).sidebar().read(cx).account_focus().clone();
            window.focus(&focus, cx);
        });
        self.cx.run_until_parked();
    }

    fn page_view(&mut self) -> gpui::AnyView {
        let shell = self.shell.clone();
        self.cx.update(|_, cx| shell.read(cx).page_view())
    }

    fn overview(&mut self) -> Entity<OverviewPage> {
        self.page_view()
            .downcast::<OverviewPage>()
            .expect("the Overview is shown")
    }

    fn palette_names(&mut self) -> Vec<String> {
        self.keys("ctrl-k");
        let shell = self.shell.clone();
        let names = self.cx.update(|_, cx| {
            shell
                .read(cx)
                .palette_entries(cx)
                .expect("the palette is open")
                .names()
                .into_iter()
                .map(String::from)
                .collect()
        });
        self.keys("escape");
        names
    }

    fn state(&mut self) -> Entity<purser_desktop::shell::state::AppState> {
        let shell = self.shell.clone();
        self.cx.update(|_, cx| shell.read(cx).state().clone())
    }
}

// ---- the history, without a window -------------------------------------------------------------

#[test]
fn the_history_keeps_only_the_nearest_page_each_way() {
    let mut h: History<&'static str> = History::default();
    h.visit(Entry::new(Route::Overview, None, Some("overview")));
    h.visit(Entry::new(Route::BillsAndIncome, None, Some("bills")));
    assert_eq!(h.back_route(), Some(&Route::BillsAndIncome));
    assert_eq!(h.kept(), 1, "only the page one step back stays alive");
    let to = h
        .back(Entry::new(Route::Budgets, None, None))
        .expect("a page before");
    assert_eq!(to.route, Route::BillsAndIncome);
    assert_eq!(to.kept, Some("bills"));
    h.keep(true, "budgets");
    assert_eq!(h.forward_route(), Some(&Route::Budgets));
    assert_eq!(h.back_route(), Some(&Route::Overview));
    // Going somewhere new empties Forward.
    h.visit(Entry::new(Route::BillsAndIncome, None, Some("bills again")));
    assert_eq!(h.forward_len(), 0);
    for _ in 0..LIMIT + 5 {
        h.visit(Entry::new(Route::Spending, None, None));
    }
    assert_eq!(h.back_len(), LIMIT);
    assert!(h.back(Entry::new(Route::Import, None, None)).is_some());
    h.clear();
    assert!(h.back(Entry::new(Route::Import, None, None)).is_none());
}

// ---- Back and Forward in the window -------------------------------------------------------------

#[gpui::test]
fn alt_left_and_alt_right_go_back_and_forward_to_the_same_page(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let overview = app.overview();
    assert!(app.drawn("nav-back-off"), "Back is there, switched off");
    app.go(Route::BillsAndIncome);
    // Bills & income draws the page header, with Back in it.
    assert!(app.drawn("page-header"));
    assert!(app.drawn("nav-back"));
    app.keys("alt-left");
    assert_eq!(app.route(), Route::Overview);
    assert_eq!(
        app.overview(),
        overview,
        "one step back is the page itself, as it was left"
    );
    assert!(
        app.drawn("nav-forward"),
        "Forward now goes to Bills & income"
    );
    app.keys("alt-right");
    assert_eq!(app.route(), Route::BillsAndIncome);
}

#[gpui::test]
fn the_mouse_side_buttons_go_back_and_forward(cx: &mut TestAppContext) {
    let mut app = open(cx);
    app.go(Route::Budgets);
    let at = gpui::point(gpui::px(400.), gpui::px(300.));
    app.cx.simulate_mouse_down(
        at,
        MouseButton::Navigate(NavigationDirection::Back),
        Modifiers::none(),
    );
    app.cx.run_until_parked();
    assert_eq!(app.route(), Route::Overview);
    app.cx.simulate_mouse_down(
        at,
        MouseButton::Navigate(NavigationDirection::Forward),
        Modifiers::none(),
    );
    app.cx.run_until_parked();
    assert_eq!(app.route(), Route::Budgets);
}

#[gpui::test]
fn the_back_button_goes_back(cx: &mut TestAppContext) {
    let mut app = open(cx);
    app.go(Route::Import);
    app.click("nav-back");
    assert_eq!(app.route(), Route::Overview);
}

#[gpui::test]
fn going_back_further_reopens_the_overview_as_it_was_left(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let first = app.overview();
    let n = app.cx.update(|_, cx| first.read(cx).recent_ids().len());
    assert!(n > 2, "synthetic recent rows");
    first.update(app.cx, |p, cx| p.choose_recent(2, cx));
    app.go(Route::BillsAndIncome);
    app.go(Route::Budgets);
    app.keys("alt-left");
    app.keys("alt-left");
    assert_eq!(app.route(), Route::Overview);
    let again = app.overview();
    assert_ne!(again, first, "two steps back the page is opened again");
    assert_eq!(
        app.cx.update(|_, cx| again.read(cx).chosen().1),
        2,
        "its chosen row is restored"
    );
}

#[gpui::test]
fn going_back_further_reopens_an_account_with_its_filters_and_row(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let id = {
        let state = app.state();
        app.cx.update(|_, cx| {
            state
                .read(cx)
                .session
                .account_named("Everyday Checking")
                .map(|a| (a.id.clone(), a.name.clone()))
                .expect("a synthetic account")
        })
    };
    app.go(Route::Account {
        id: id.0.clone(),
        name: id.1.clone(),
    });
    let first = app
        .page_view()
        .downcast::<purser_desktop::pages::account::AccountPage>()
        .expect("the account page");
    first.update(app.cx, |p, cx| {
        p.focus_register_for_test(cx);
    });
    app.click("show-voided");
    app.keys("j j");
    let (filters, row) = app.cx.update(|_, cx| {
        let p = first.read(cx);
        (p.filters(), p.focused_row().1.map(|t| t.id))
    });
    assert!(filters.show_voided);
    app.go(Route::BillsAndIncome);
    app.go(Route::Budgets);
    app.keys("alt-left");
    app.keys("alt-left");
    let again = app
        .page_view()
        .downcast::<purser_desktop::pages::account::AccountPage>()
        .expect("the account page again");
    assert_ne!(again, first, "two steps back the page is opened again");
    for _ in 0..3 {
        app.cx.update(|w, cx| w.draw(cx).clear(cx));
        app.cx.run_until_parked();
    }
    let (filters2, row2) = app.cx.update(|_, cx| {
        let p = again.read(cx);
        (p.filters(), p.focused_row().1.map(|t| t.id))
    });
    assert_eq!(filters2, filters, "its filters are restored");
    assert_eq!(row2, row, "its focused row is restored");
}

#[gpui::test]
fn open_in_register_opens_the_account_with_needs_review_on(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let id = {
        let state = app.state();
        app.cx.update(|_, cx| {
            state
                .read(cx)
                .session
                .account_named("Everyday Checking")
                .map(|a| (a.id.clone(), a.name.clone()))
                .expect("a synthetic account")
        })
    };
    app.go(Route::AccountReview {
        id: id.0.clone(),
        name: id.1.clone(),
    });
    let page = app
        .page_view()
        .downcast::<purser_desktop::pages::account::AccountPage>()
        .expect("the account page");
    for _ in 0..3 {
        app.cx.update(|w, cx| w.draw(cx).clear(cx));
        app.cx.run_until_parked();
    }
    let filters = app.cx.update(|_, cx| page.read(cx).filters());
    assert!(filters.review_only, "Needs review is on");
    // A row's History opens in its sheet (the agent panel's Transaction history).
    let row = app
        .cx
        .update(|_, cx| page.read(cx).focused_row().1.map(|t| t.id))
        .expect("a row needing review");
    page.update_in(app.cx, |p, w, cx| p.open_history_of(&row, w, cx));
    app.cx.run_until_parked();
    assert_eq!(
        app.cx.update(|_, cx| page.read(cx).sheet_key()),
        Some("history")
    );
}

#[gpui::test]
fn with_nowhere_to_go_back_says_so(cx: &mut TestAppContext) {
    let mut app = open(cx);
    app.keys("alt-left");
    assert_eq!(app.route(), Route::Overview);
    assert!(app.drawn("shell-notice"));
}

#[gpui::test]
fn signing_out_clears_the_history(cx: &mut TestAppContext) {
    let mut app = open(cx);
    app.go(Route::Budgets);
    let shell = app.shell.clone();
    app.cx.update(|w, cx| {
        shell.update(cx, |_, cx| cx.notify());
        w.dispatch_action(Box::new(commands::SignOut), cx)
    });
    app.cx.run_until_parked();
    let nav = app
        .cx
        .update(|_, cx| purser_desktop::kit::page_header::NavState::get(cx));
    assert_eq!(nav.back, None, "the previous person's pages are gone (L67)");
}

// ---- commands and keys ---------------------------------------------------------------------------

#[gpui::test]
fn the_palette_lists_every_settings_section_and_the_account_commands(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let names = app.palette_names();
    for want in [
        "Settings › Connections",
        "Settings › Users",
        "Settings › Rename rules",
        "Your account",
        "Add account…",
        "Add asset…",
        "About Purser",
        "Back",
        "Forward",
        "Quit",
    ] {
        assert!(names.iter().any(|n| n == want), "{want} in {names:?}");
    }
    assert!(
        !names.iter().any(|n| n == "Reconcile…"),
        "Reconcile is an account page's"
    );
    app.go(Route::Account {
        id: "syn-checking".into(),
        name: "Everyday Checking".into(),
    });
    let names = app.palette_names();
    assert!(names.iter().any(|n| n == "Account options…"));
    assert!(names.iter().any(|n| n == "Reconcile…"));
}

#[gpui::test]
fn add_account_opens_the_accounts_list(cx: &mut TestAppContext) {
    let mut app = open(cx);
    app.cx
        .update(|w, cx| w.dispatch_action(Box::new(commands::AddAccount), cx));
    app.cx.run_until_parked();
    assert_eq!(app.route(), Route::Accounts);
}

#[gpui::test]
fn the_standard_desktop_keys_work(cx: &mut TestAppContext) {
    let mut app = open(cx);
    app.keys("ctrl-,");
    assert_eq!(
        app.route(),
        Route::Settings {
            section: String::new()
        }
    );
    app.keys("f1");
    let shell = app.shell.clone();
    assert!(app.cx.update(|_, cx| shell.read(cx).keys_open()));
    app.keys("escape");
    app.go(Route::Overview);
    // Ctrl+F, as `/`, reaches the sidebar's search outside a page that searches.
    app.keys("ctrl-f");
    let sidebar = app.cx.update(|_, cx| shell.read(cx).sidebar().clone());
    assert!(
        app.cx
            .update(|w, cx| sidebar.read(cx).search_focused(w, cx))
    );
}

#[gpui::test]
fn a_command_that_cannot_run_here_says_why(cx: &mut TestAppContext) {
    let mut app = open(cx);
    // `n` on the Overview, which adds nothing.
    app.keys("n");
    assert!(app.drawn("shell-notice"));
    let words = shell::unavailable_words(commands::CommandId::AddItem, &Route::Overview);
    assert_eq!(
        words,
        "Add transaction is not available on Overview. It works on pages that add something (an account's register, Bills & income)."
    );
}

// ---- About -----------------------------------------------------------------------------------------

#[gpui::test]
fn about_opens_from_the_sidebar_and_esc_closes_it(cx: &mut TestAppContext) {
    let mut app = open(cx);
    app.click("sidebar-user");
    app.click("menu-about");
    assert!(!app.drawn("account-menu"), "choosing closes the menu");
    assert!(app.drawn("about"));
    app.keys("escape");
    assert!(!app.drawn("about"));
    let lines = purser_desktop::shell::about::lines();
    assert_eq!(lines[0], "Purser");
    assert!(lines[1].starts_with("Version "));
    assert!(
        lines
            .iter()
            .any(|l| l.contains("PolyForm Noncommercial 1.0.0"))
    );
    assert!(lines.iter().any(|l| l.starts_with("Source code: https://")));
}

// ---- the account row (L131) ----------------------------------------------------------------------

#[test]
fn the_account_menu_says_what_the_palette_says() {
    let items = sidebar::account_items();
    let names: Vec<String> = items.iter().map(|i| i.name.to_string()).collect();
    assert_eq!(names, ["your-account", "about", "sign-out"]);
    let labels: Vec<String> = items.iter().map(|i| i.label.to_string()).collect();
    assert_eq!(labels, ["Your account", "About Purser", "Sign out"]);
    // Sign out stands apart, after a line; it asks nothing, so it is not drawn as destructive.
    assert!(items[2].group && !items[2].destructive);
    assert!(items.iter().all(|i| !i.disabled));
    // The registry's pointer paths name the row.
    for id in [
        commands::CommandId::YourAccount,
        commands::CommandId::About,
        commands::CommandId::SignOut,
    ] {
        let pointer = commands::spec(id).pointer;
        assert!(
            pointer.starts_with("Sidebar: your e-mail address, then "),
            "{pointer}"
        );
    }
    assert_eq!(
        sidebar::account_row_name(Some("alex@example.com")),
        "Account, signed in as alex@example.com"
    );
    assert_eq!(sidebar::account_row_name(None), "Account");
}

#[gpui::test]
fn the_sidebars_foot_is_one_row_that_opens_the_account_menu(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let state = app.state();
    app.cx.update(|_, cx| {
        state.update(cx, |s, cx| {
            s.session.user = Some("alex@example.com".into());
            cx.notify()
        })
    });
    assert!(app.drawn("sidebar-user"));
    assert!(!app.drawn("account-menu"), "closed until it is pressed");
    assert!(!app.drawn("sidebar-about") && !app.drawn("sign-out"));

    // A press opens the menu above the row, inside the window.
    app.click("sidebar-user");
    assert!(app.account_menu_open());
    assert!(app.drawn("account-menu"));
    let row = app.cx.debug_bounds("sidebar-user").unwrap();
    let menu = app.cx.debug_bounds("account-menu").unwrap();
    assert!(
        menu.bottom() <= row.top() + gpui::px(1.),
        "the menu is above its row: {menu:?} {row:?}"
    );
    assert!(menu.left() >= gpui::px(0.) && menu.top() >= gpui::px(0.));
    for item in ["menu-your-account", "menu-about", "menu-sign-out"] {
        assert!(app.drawn(item), "{item}");
    }

    // A second press on the row closes it and does not open it again.
    app.click("sidebar-user");
    assert!(!app.account_menu_open());
    assert!(!app.drawn("account-menu"));

    // The next press opens it again. Esc closes it; a press elsewhere closes it; nothing was
    // chosen.
    app.click("sidebar-user");
    assert!(
        app.account_menu_open(),
        "the press after a closing press opens"
    );
    app.keys("escape");
    assert!(!app.account_menu_open());
    app.click("sidebar-user");
    assert!(app.account_menu_open());
    app.click("sidebar-search");
    assert!(!app.account_menu_open());
    assert_eq!(app.route(), Route::Overview);

    // From the keyboard: Enter opens it on the focused row, Esc gives the focus back to the
    // row, the list keys move, Enter chooses.
    app.focus_account_row();
    app.press("enter");
    assert!(app.account_menu_open(), "Enter opens it");
    app.keys("escape");
    assert!(!app.account_menu_open());
    app.press("space");
    assert!(app.account_menu_open(), "the focus came back to the row");
    app.keys("j enter");
    assert!(!app.account_menu_open());
    assert!(app.drawn("about"), "the second item is About Purser");
    app.keys("escape");
    assert!(!app.drawn("about"));
}

// ---- feedback ----------------------------------------------------------------------------------------

#[test]
fn the_status_line_leaves_out_what_does_not_fit_whole() {
    assert_eq!(fitting(&[100., 200., 150.], 500., 16.), [true, true, true]);
    // The feeds do not fit; the smaller part after them still does.
    assert_eq!(
        fitting(&[100., 200., 300., 50.], 400., 16.),
        [true, true, false, true]
    );
    // A text system that measures nothing keeps everything.
    assert_eq!(fitting(&[0., 0.], 10., 16.), [true, true]);
}

#[test]
fn the_bank_feeds_part_says_what_the_feeds_do() {
    let feed = |status: &str| {
        serde_json::from_value::<purser_desktop::accounts::ApiConnection>(serde_json::json!({
            "id": "c1", "provider": "simplefin", "status": status
        }))
        .unwrap()
    };
    assert_eq!(feeds_words(None), None, "not known: not said");
    assert_eq!(feeds_words(Some(&[])).as_deref(), Some("No bank feeds"));
    assert_eq!(
        feeds_words(Some(&[feed("active"), feed("error")])).as_deref(),
        Some("Bank feeds: 1 of 2 active")
    );
}

#[gpui::test]
fn the_status_line_names_the_feeds_and_the_sidebar_the_person(cx: &mut TestAppContext) {
    let mut app = open(cx);
    assert!(app.drawn("status-feeds"), "the synthetic feeds are read");
    let state = app.state();
    app.cx.update(|_, cx| {
        state.update(cx, |s, cx| {
            s.session.user = Some("alex@example.com".into());
            cx.notify()
        })
    });
    app.click("sidebar-user");
    app.click("menu-your-account");
    assert_eq!(
        app.route(),
        Route::Settings {
            section: "security".into()
        }
    );
    app.click("status-feeds");
    assert_eq!(
        app.route(),
        Route::Settings {
            section: "connections".into()
        }
    );
}

#[gpui::test]
fn an_inert_copy_says_so_above_every_page(cx: &mut TestAppContext) {
    let mut app = open(cx);
    assert!(!app.drawn("inert-copy"));
    let state = app.state();
    app.cx.update(|_, cx| {
        state.update(cx, |s, cx| {
            s.inert = true;
            cx.notify()
        })
    });
    assert!(app.drawn("inert-copy"));
    app.go(Route::Budgets);
    assert!(app.drawn("inert-copy"));
}

#[gpui::test]
fn the_sidebar_says_when_there_are_no_accounts_or_they_failed(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let state = app.state();
    app.cx.update(|_, cx| {
        state.update(cx, |s, cx| {
            s.session.groups.clear();
            cx.notify()
        })
    });
    assert!(app.drawn("sidebar-no-accounts"));
    app.cx.update(|_, cx| {
        state.update(cx, |s, cx| {
            s.accounts_error = Some("Purser could not reach your server.".into());
            cx.notify()
        })
    });
    assert!(app.drawn("sidebar-accounts-error"));
}

#[gpui::test]
fn the_sidebar_remembers_its_folded_groups(cx: &mut TestAppContext) {
    let dir = std::env::temp_dir().join(format!("purser-nav-folds-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    {
        let mut app = open_in(cx, Some(dir.clone()));
        let shell = app.shell.clone();
        let sidebar = app.cx.update(|_, cx| shell.read(cx).sidebar().clone());
        let ix = app.cx.update(|_, cx| {
            sidebar
                .read(cx)
                .items(cx)
                .iter()
                .position(|i| matches!(i, shell::sidebar::NavItem::Group { .. }))
                .expect("a group")
        });
        let selector: &'static str = Box::leak(format!("nav-{ix}").into_boxed_str());
        app.click(selector);
    }
    let folded = shell::sidebar::load_folded(&dir);
    assert_eq!(folded.len(), 1, "the fold is written down: {folded:?}");
    std::fs::remove_dir_all(&dir).unwrap();
}

// ---- the Overview ----------------------------------------------------------------------------------

#[gpui::test]
fn a_recent_row_opens_its_account_at_that_row(cx: &mut TestAppContext) {
    let report = std::env::temp_dir().join(format!("purser-nav-rows-{}.jsonl", std::process::id()));
    let _ = std::fs::remove_file(&report);
    let mut app = open_reporting(cx, report.clone());
    let page = app.overview();
    let id = app.cx.update(|_, cx| page.read(cx).recent_ids()[0].clone());
    app.click("overview-recent-0");
    assert!(matches!(app.route(), Route::Account { .. }));
    // The register was asked for that row (the synthetic Overview's rows are not in the
    // synthetic registers, so the register's own tests check the selecting).
    let opened: Vec<serde_json::Value> = std::fs::read_to_string(&report)
        .unwrap_or_default()
        .lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .filter(|e| e["event"] == "item_opened")
        .map(|e| e["data"].clone())
        .collect();
    assert_eq!(opened.last().unwrap()["transaction"], id.as_str());
    let _ = std::fs::remove_file(&report);
}

#[gpui::test]
fn the_checklist_shows_open_steps_and_dismiss_is_remembered(cx: &mut TestAppContext) {
    let dir = std::env::temp_dir().join(format!("purser-nav-checklist-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut app = open_in(cx, Some(dir.clone()));
    let page = app.overview();
    let setup = checklist::build(Reads {
        config: Some(serde_json::json!({"encryption": {"key_acknowledged_at": null}})),
        tokens: Some(vec![]),
        connections: Some(vec![]),
    });
    page.update(app.cx, |p, cx| p.show_setup(setup, cx));
    assert!(app.drawn("overview-checklist"));
    app.click("overview-step-key-go");
    assert_eq!(
        app.route(),
        Route::Settings {
            section: "setup".into()
        }
    );
    app.keys("alt-left");
    assert_eq!(app.route(), Route::Overview, "Back returns to the Overview");
    app.click("overview-checklist-dismiss");
    assert!(!app.drawn("overview-checklist"));
    assert!(checklist::dismissed(&dir));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn the_checklist_follows_the_web() {
    let discovered = |name: &str, mapped: bool| Discovered {
        external_id: format!("ext-{name}"),
        name: Some(name.into()),
        org: Some("Example Bank".into()),
        mapped_account_id: mapped.then(|| "acc".into()),
        ignored: false,
    };
    // A fresh instance: the key, the feed and the agent are to do; no mapping step without a
    // fetch.
    let fresh = checklist::build(Reads {
        config: Some(serde_json::json!({"encryption": {"key_acknowledged_at": null}})),
        tokens: Some(vec![]),
        connections: Some(vec![]),
    });
    let ids: Vec<&str> = fresh.items.iter().map(|i| i.id).collect();
    assert_eq!(ids, ["key", "feed", "agent"]);
    assert!(fresh.items.iter().all(|i| !i.done));
    // A fetched feed with nothing mapped: the mapping step names what waits.
    let waiting = checklist::build(Reads {
        config: None,
        tokens: Some(vec![serde_json::json!({"kind": "api"})]),
        connections: Some(vec![Some(Ok(vec![discovered("Checking", false)]))]),
    });
    let map = waiting
        .items
        .iter()
        .find(|i| i.id == "map")
        .expect("the mapping step");
    assert_eq!(
        map.detail.as_deref(),
        Some(
            "Not in Purser yet: Checking (Example Bank). Map each to a Purser account, or ignore it."
        )
    );
    assert!(waiting.items.iter().find(|i| i.id == "agent").unwrap().done);
    assert!(waiting.new_accounts().is_empty(), "setup's own step has it");
    // After the first mapping a new account is the New bank accounts card's.
    let later = checklist::build(Reads {
        config: None,
        tokens: None,
        connections: Some(vec![Some(Ok(vec![
            discovered("Checking", true),
            discovered("Savings", false),
        ]))]),
    });
    assert!(!later.items.iter().any(|i| i.id == "map"));
    assert_eq!(later.new_accounts().len(), 1);
    assert_eq!(
        checklist::new_accounts_words(1).0,
        "1 bank account not in Purser yet"
    );
    // A failed discovered read is never "nothing waiting".
    let failed = checklist::build(Reads {
        config: None,
        tokens: None,
        connections: Some(vec![Some(Err(()))]),
    });
    assert!(!failed.ready);
    assert!(failed.new_accounts().is_empty());
}
