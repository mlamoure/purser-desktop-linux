//! The account page's one scroll region (issue #50, L55) on synthetic data, through GPUI's test
//! platform: the register fills the window between the fixed parts (the header, the chart, the
//! tabs and filters, the column heads above; the footer below), the wheel and the keys move
//! only the register, the chart folds and unfolds by key and pointer, the choice survives a
//! restart, and a short window starts with the chart folded. The agent panel docks beside the
//! page only where the register keeps its narrowest complete row, and lies over the page (Esc
//! closes it) where it would not. The desktop suite repeats these against the test server
//! (tests/desktop, the `layout` check).

use gpui::{
    Bounds, Modifiers, Pixels, ScrollDelta, ScrollEvent, ScrollSource, TestAppContext, TouchPhase,
    VisualTestContext, point, px, size,
};
use gpui_component::Root;
use purser_desktop::commands;
use purser_desktop::config::{Config, StartPage};
use purser_desktop::nav::Route;
use purser_desktop::pages::account::{self, AccountPage};
use purser_desktop::shell::{self, Shell};
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

struct App<'a> {
    shell: gpui::Entity<Shell>,
    cx: &'a mut VisualTestContext,
    report: PathBuf,
}

fn temp(name: &str) -> PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    std::env::temp_dir().join(format!(
        "purser-layout-test-{name}-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    ))
}

/// The app on the account page, in a window of `height` logical pixels, remembering its
/// choices in `config_dir`.
fn open<'a>(cx: &'a mut TestAppContext, height: f32, config_dir: &Path) -> App<'a> {
    open_sized(cx, 1600.0, height, config_dir)
}

/// The same, `width` wide.
fn open_sized<'a>(
    cx: &'a mut TestAppContext,
    width: f32,
    height: f32,
    config_dir: &Path,
) -> App<'a> {
    let report = temp("report").with_extension("jsonl");
    cx.update(|cx| {
        gpui_component::init(cx);
        let bindings = commands::key_bindings(cx);
        cx.bind_keys(bindings);
    });
    let slot: Rc<RefCell<Option<gpui::Entity<Shell>>>> = Rc::default();
    let config = Config {
        synthetic: true,
        memory_secrets: true,
        synthetic_rows: 2_000,
        report: Some(report.clone()),
        watch_desktop: false,
        config_dir: Some(config_dir.to_path_buf()),
        start: Some(StartPage::AccountNamed("Everyday Checking".into())),
        ..Config::default()
    };
    let s = slot.clone();
    let (_root, vcx) = cx.add_window_view(move |window, cx| {
        let view = shell::build(config, window, cx);
        *s.borrow_mut() = Some(view.clone());
        Root::new(view, window, cx)
    });
    vcx.simulate_resize(size(px(width), px(height)));
    vcx.run_until_parked();
    let shell = slot.borrow().clone().expect("shell built");
    let mut app = App {
        shell,
        cx: vcx,
        report,
    };
    app.settle();
    app
}

impl App<'_> {
    /// Draw until the layout rests (the chart's fold reads the last frame's layout).
    fn settle(&mut self) {
        for _ in 0..4 {
            self.cx.update(|window, cx| window.draw(cx).clear(cx));
            self.cx.run_until_parked();
        }
    }

    fn keys(&mut self, keys: &str) {
        self.cx.simulate_keystrokes(keys);
        self.settle();
    }

    fn bounds(&mut self, selector: &'static str) -> Option<Bounds<Pixels>> {
        self.cx.update(|window, cx| window.draw(cx).clear(cx));
        self.cx.debug_bounds(selector)
    }

    fn must(&mut self, selector: &'static str) -> Bounds<Pixels> {
        self.bounds(selector)
            .unwrap_or_else(|| panic!("nothing drawn as {selector:?}"))
    }

    fn click(&mut self, selector: &'static str) {
        let b = self.must(selector);
        self.cx
            .executor()
            .advance_clock(std::time::Duration::from_secs(1));
        self.cx.simulate_click(b.center(), Modifiers::none());
        self.settle();
    }

    fn wheel(&mut self, at: gpui::Point<Pixels>, dy: f32) {
        self.cx.simulate_event(ScrollEvent {
            position: at,
            delta: ScrollDelta::Pixels(point(px(0.0), px(dy))),
            modifiers: Modifiers::none(),
            touch_phase: TouchPhase::Moved,
            source: ScrollSource::Pointer,
        });
        self.settle();
    }

    fn resize(&mut self, width: f32, height: f32) {
        self.cx.simulate_resize(size(px(width), px(height)));
        self.settle();
        self.finish_motion();
    }

    /// Let the agent panel's slide run to its end.
    fn finish_motion(&mut self) {
        self.cx
            .executor()
            .advance_clock(std::time::Duration::from_millis(500));
        self.settle();
    }

    fn panel(&mut self) -> (bool, bool) {
        let shell = self.shell.clone();
        self.cx.update(|_, cx| {
            let s = shell.read(cx);
            (s.agent().read(cx).open, s.agent_panel_overlays())
        })
    }

    fn read<R>(&mut self, f: impl FnOnce(&AccountPage) -> R) -> R {
        let shell = self.shell.clone();
        self.cx.update(|_, cx| {
            let page = shell
                .read(cx)
                .page_view()
                .downcast::<AccountPage>()
                .expect("the account page");
            f(page.read(cx))
        })
    }

    /// Open an account's page.
    fn go(&mut self, id: &str, name: &str) {
        let (id, name) = (id.to_string(), name.to_string());
        self.cx
            .update(|w, cx| shell::navigate(Route::Account { id, name }, w, cx));
        self.settle();
    }

    /// The forecast range the page's chart is asked for.
    fn forecast(&mut self) -> Option<u32> {
        let shell = self.shell.clone();
        self.cx.update(|_, cx| {
            let page = shell.read(cx).page_view().downcast::<AccountPage>();
            page.expect("the account page").read(cx).chart_forecast(cx)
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

    /// Where the fixed parts are: the header, the column heads, the footer.
    fn fixed(&mut self) -> [Bounds<Pixels>; 3] {
        [
            self.must("page-header"),
            self.must("register-heads"),
            self.must("register-showing"),
        ]
    }
}

impl Drop for App<'_> {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.report);
    }
}

#[gpui::test]
fn the_register_is_the_one_scroll_region(cx: &mut TestAppContext) {
    let dir = temp("config");
    let mut app = open(cx, 1400.0, &dir);
    assert!(
        app.read(|p| p.chart_shown()),
        "a tall window shows the chart"
    );
    assert!(app.bounds("account-chart").is_some());
    let fixed = app.fixed();
    let register = app.must("register");
    // The register fills what the parts above and below it leave.
    let footer = fixed[2];
    assert!(
        register.bottom() <= footer.top() && footer.top() - register.bottom() < px(40.0),
        "the register reaches the footer: {register:?} {footer:?}"
    );
    assert!(app.read(|p| p.rows_in_view()) >= 8);

    // The wheel anywhere over the register moves the register, and nothing else.
    let middle = register.center();
    app.wheel(middle, -600.0);
    let (rows, top) = app.read(|p| p.scrolled());
    assert!(rows > 500.0, "the register scrolled: {rows}");
    assert_eq!(top, 0.0, "the parts above it stay put");
    assert_eq!(
        app.fixed(),
        fixed,
        "the header, the heads and the footer keep their bounds"
    );

    // The keys move the register's rows, never the page.
    app.keys("end");
    assert_eq!(app.read(|p| p.focused_row().0), 2_000);
    app.keys("k k j home");
    assert_eq!(app.read(|p| p.scrolled()), (0.0, 0.0));
    app.keys("pagedown pagedown j");
    assert_eq!(app.read(|p| p.scrolled().1), 0.0);
    assert_eq!(app.fixed(), fixed);
    let _ = std::fs::remove_dir_all(&dir);
}

#[gpui::test]
fn the_chart_folds_by_key_and_pointer_and_the_choice_is_remembered(cx: &mut TestAppContext) {
    let dir = temp("config");
    {
        let mut app = open(cx, 1400.0, &dir);
        let rows = app.read(|p| p.rows_in_view());
        let heads = app.must("register-heads");
        // (The test's window opens small before it is resized: that folded and unfolded it.)
        let before = app.events("chart_shown").len();
        // `g` folds it; the register takes its room.
        app.keys("g");
        assert!(!app.read(|p| p.chart_shown()));
        assert!(app.bounds("account-chart").is_none());
        assert!(app.must("register-heads").top() < heads.top());
        assert!(app.read(|p| p.rows_in_view()) > rows);
        // The header's button unfolds it.
        app.click("account-chart-toggle");
        assert!(app.read(|p| p.chart_shown()));
        assert!(app.bounds("account-chart").is_some());
        assert_eq!(app.read(|p| p.rows_in_view()), rows);
        // And folds it again: the choice outlives the run.
        app.click("account-chart-toggle");
        assert!(!app.read(|p| p.chart_shown()));
        let shown: Vec<(bool, bool)> = app.events("chart_shown")[before..]
            .iter()
            .map(|e| {
                (
                    e["shown"].as_bool().unwrap(),
                    e["chosen"].as_bool().unwrap(),
                )
            })
            .collect();
        assert_eq!(shown, [(false, true), (true, true), (false, true)]);
    }
    let mut again = open(cx, 1400.0, &dir);
    assert!(
        !again.read(|p| p.chart_shown()),
        "the chart stays folded after a restart"
    );
    assert!(again.bounds("account-chart").is_none());
    again.keys("g");
    assert!(again.read(|p| p.chart_shown()));
    drop(again);
    // Shown by choice, it shows after a restart even in a window that would have folded it.
    let mut short = open(cx, 700.0, &dir);
    assert!(short.read(|p| p.chart_shown()));
    let event = short.events("chart_shown").last().cloned().unwrap();
    assert_eq!(event["chosen"], true);
    let _ = std::fs::remove_dir_all(&dir);
}

#[gpui::test]
fn a_laptop_window_shows_the_short_chart_and_eight_rows(cx: &mut TestAppContext) {
    // The short chart with its figures beside it, the one-line header and the compact balance
    // band leave the window the chart and at least eight register rows, so it is shown by
    // default (#81, amends L55's fold). On the desktop that is a 1,000 px window (the review
    // captures); the test platform's fonts draw every line taller, so its window is 1,150 px,
    // and the summary band of this account (a bank feed's) is drawn as well.
    let dir = temp("config");
    let mut app = open(cx, 1150.0, &dir);
    assert!(app.read(|p| p.chart_shown()), "the chart shows");
    assert!(app.bounds("account-chart").is_some());
    let rows = app.read(|p| p.rows_in_view());
    assert!(rows >= 8, "eight rows beside the chart: {rows}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[gpui::test]
fn a_short_window_starts_with_the_chart_folded(cx: &mut TestAppContext) {
    let dir = temp("config");
    let mut app = open(cx, 700.0, &dir);
    assert!(
        !app.read(|p| p.chart_shown()),
        "the chart would leave the register under eight rows"
    );
    assert!(app.bounds("account-chart").is_none());
    let event = app.events("chart_shown").last().cloned().unwrap();
    assert_eq!(event["shown"], false);
    assert_eq!(event["short_window"], true);
    // The footer stays in the window.
    let footer = app.must("register-showing");
    assert!(footer.bottom() <= px(700.0));

    // The window grows: the chart comes back.
    app.cx.simulate_resize(size(px(1600.0), px(1400.0)));
    app.settle();
    assert!(app.read(|p| p.chart_shown()));
    assert!(app.read(|p| p.rows_in_view()) >= 8);

    // Shown by the person, the chart stays shown however short the window, until they hide it.
    app.cx.simulate_resize(size(px(1600.0), px(700.0)));
    app.settle();
    assert!(!app.read(|p| p.chart_shown()));
    app.keys("g");
    assert!(app.read(|p| p.chart_shown()));
    app.cx.simulate_resize(size(px(1600.0), px(650.0)));
    app.settle();
    assert!(app.read(|p| p.chart_shown()));
    let _ = std::fs::remove_dir_all(&dir);
}

#[gpui::test]
fn a_window_too_short_for_the_fixed_parts_keeps_every_control_reachable(cx: &mut TestAppContext) {
    let dir = temp("config");
    let mut app = open(cx, 420.0, &dir);
    assert!(!app.read(|p| p.chart_shown()));
    // The register keeps three rows and the footer stays in the window; the parts above
    // scroll on their own, beside the register.
    assert!(app.read(|p| p.rows_in_view()) >= 3);
    let footer = app.must("register-showing");
    assert!(footer.bottom() <= px(420.0), "{footer:?}");
    // `n` opens Add transaction: the parts above scroll to show it.
    app.keys("n");
    let form = app.must("add-form");
    let top = app.must("account-top");
    assert!(
        form.bottom() > top.top() && form.top() < top.bottom(),
        "the form is in view: {form:?} in {top:?}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[gpui::test]
fn the_chart_shown_in_a_short_window_comes_into_view(cx: &mut TestAppContext) {
    let dir = temp("config");
    let mut app = open(cx, 640.0, &dir);
    assert!(!app.read(|p| p.chart_shown()));
    app.keys("g");
    assert!(app.read(|p| p.chart_shown()));
    // The parts above the register scroll on their own here: the chart is brought into view.
    let chart = app.must("account-chart");
    let top = app.must("account-top");
    assert!(
        app.read(|p| p.scrolled().1) > 0.0,
        "the parts above scrolled to the chart"
    );
    assert!(
        chart.top() < top.bottom() && chart.bottom() > top.top(),
        "the chart is in view: {chart:?} in {top:?}"
    );
    // The register keeps its three rows and the footer its place.
    assert!(app.read(|p| p.rows_in_view()) >= 3);
    assert!(app.must("register-showing").bottom() <= px(640.0));
    let _ = std::fs::remove_dir_all(&dir);
}

#[gpui::test]
fn the_agent_panel_docks_while_the_register_keeps_a_complete_row(cx: &mut TestAppContext) {
    let dir = temp("config");
    let mut app = open_sized(cx, 2000.0, 1000.0, &dir);
    let shell = app.shell.clone();
    // A panel the person has dragged wide, so the window where it stops docking stays wide
    // enough for the sidebar's 20rem (from 1280 px) and the arithmetic below holds.
    app.cx.update(|_, cx| {
        let agent = shell.read(cx).agent().clone();
        agent.update(cx, |a, cx| {
            a.width = px(720.0);
            cx.notify();
        })
    });
    app.settle();
    let row = app
        .cx
        .update(|_, cx| f32::from(shell.read(cx).agent_panel_row()));
    assert!(
        (400.0..700.0).contains(&row),
        "the narrowest complete row, the compact one, measured: {row}"
    );
    assert_eq!(app.panel(), (true, false), "a wide window docks the panel");
    let register = app.must("register");
    let panel = app.must("agent-panel");
    assert!(app.bounds("agent-panel-overlay").is_none());
    assert!(
        register.right() <= panel.left(),
        "docked, the panel sits beside the register: {register:?} {panel:?}"
    );

    // The register narrows with the window, pixel for pixel, while the panel docks. Where it
    // keeps exactly its narrowest complete row (compact: no balance or History), the panel still
    // docks; one pixel narrower, the panel lies over the page instead.
    // The rows lie inside the register's 1px border.
    let spare = f32::from(register.size.width) - 2.0 - row;
    assert!(spare > 0.0, "a 2000px window leaves room: {spare}");
    let edge = 2000.0 - spare;
    assert!(
        edge >= 1280.0,
        "the sidebar keeps its width down to the edge: {edge}"
    );
    app.resize(edge, 1000.0);
    assert_eq!(app.panel(), (true, false), "{edge}px still docks it");
    assert_eq!(f32::from(app.must("register").size.width) - 2.0, row);
    assert!(
        app.bounds("register-head-balance").is_none(),
        "the compact row beside the docked panel"
    );
    app.resize(edge - 1.0, 1000.0);
    assert_eq!(
        app.panel(),
        (false, false),
        "before any choice, the panel closes where it would lie over the page ({}px)",
        edge - 1.0
    );
    app.resize(edge, 1000.0);
    assert_eq!(app.panel(), (true, false), "and opens where it docks again");

    // Opened by the person in a narrow window, it slides in from the right over the page, which
    // keeps its full width under it.
    app.resize(1100.0, 800.0);
    assert_eq!(app.panel(), (false, false));
    let under = app.must("register");
    let whole = app.bounds("register-head-balance").is_some();
    app.keys("ctrl-.");
    assert_eq!(
        app.panel(),
        (true, true),
        "the panel key opens it over the page"
    );
    assert!(
        app.must("agent-panel-overlay").right() > px(1100.0),
        "it slides in from the right"
    );
    app.finish_motion();
    let overlay = app.must("agent-panel-overlay");
    assert_eq!(overlay.right(), px(1100.0), "it lies at the window's edge");
    assert!(overlay.left() < under.right(), "it lies over the register");
    assert!(
        overlay.top() >= app.must("agent-panel-toggle").bottom(),
        "it lies below the agent bar, whose Hide panel stays in reach"
    );
    assert_eq!(
        app.must("register"),
        under,
        "the page keeps its width under it"
    );
    assert_eq!(
        app.bounds("register-head-balance").is_some(),
        whole,
        "the columns follow the page's own width, not the panel's"
    );
    let modes: Vec<bool> = app
        .events("agent_panel_mode")
        .iter()
        .map(|e| e["overlay"].as_bool().unwrap())
        .collect();
    assert_eq!(modes.first(), Some(&false));
    assert_eq!(modes.last(), Some(&true));

    // Esc in the panel closes it, and the focus goes back to the register: j moves its
    // selection.
    app.keys("escape");
    assert!(!app.panel().0, "Esc closes the overlaid panel");
    assert!(app.bounds("agent-panel-overlay").is_none());
    assert_eq!(app.must("register"), under, "the page did not move");
    let before = app.read(|p| p.focused_row().0);
    app.keys("j");
    assert_eq!(app.read(|p| p.focused_row().0), before + 1);

    // The panel key closes it too; Esc from the register closes it as well, and a press on the
    // page leaves it open.
    app.keys("ctrl-.");
    assert_eq!(app.panel(), (true, true));
    app.keys("ctrl-.");
    assert!(!app.panel().0, "the panel key closes it");
    app.keys("ctrl-.");
    app.finish_motion();
    app.click("register");
    assert_eq!(
        app.panel(),
        (true, true),
        "a press on the page leaves it open"
    );
    app.keys("escape");
    assert!(!app.panel().0, "Esc on the register closes it");

    // The agent bar's Hide panel closes it, as when it docks.
    app.keys("ctrl-.");
    app.finish_motion();
    app.click("agent-panel-toggle");
    assert!(!app.panel().0, "the agent bar's Hide panel closes it");

    // Once the person has chosen, the choice holds: open, it docks in a wide window and lies over
    // the page in a narrow one; Esc leaves a docked panel alone.
    app.keys("ctrl-.");
    app.resize(2000.0, 1000.0);
    assert_eq!(app.panel(), (true, false));
    app.keys("escape");
    assert_eq!(
        app.panel(),
        (true, false),
        "Esc does not close a docked panel"
    );
    app.resize(1100.0, 800.0);
    assert_eq!(
        app.panel(),
        (true, true),
        "the open panel lies over the page"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// The favorite star after the account's name (server #1580): `f`, a click and the palette all
/// change it, and it moves nothing in the header.
#[gpui::test]
fn the_favorite_star_has_a_key_and_a_pointer_path(cx: &mut TestAppContext) {
    let dir = temp("favorite");
    let mut app = open(cx, 1000.0, &dir);
    let star = app.cx.debug_bounds("account-favorite").expect("the star");
    let options = app.cx.debug_bounds("account-options").unwrap();
    let header = app.cx.debug_bounds("page-header").unwrap();
    app.cx.simulate_keystrokes("f");
    app.settle();
    let sent = |app: &App| -> Vec<bool> {
        app.events("account_favorite")
            .iter()
            .map(|e| e["favorite"] == true)
            .collect()
    };
    assert_eq!(sent(&app), [true]);
    app.cx
        .simulate_click(star.center(), gpui::Modifiers::none());
    app.settle();
    assert_eq!(sent(&app), [true, false], "the click removes what f added");
    assert_eq!(app.cx.debug_bounds("account-favorite"), Some(star));
    assert_eq!(app.cx.debug_bounds("account-options"), Some(options));
    assert_eq!(app.cx.debug_bounds("page-header"), Some(header));
    // From the palette, by its name.
    app.cx.simulate_keystrokes("ctrl-k");
    app.cx.simulate_input("favorites");
    app.cx.simulate_keystrokes("enter");
    app.settle();
    assert_eq!(sent(&app), [true, false, true]);
    let _ = std::fs::remove_dir_all(&dir);
}

/// An account option's sheet lies over the account page itself, not only over a list that hosts
/// it: Rename and Reconcile (server #1612) from the palette. The page keeps its width and Esc
/// closes the sheet.
#[gpui::test]
fn an_account_options_sheet_opens_over_the_page(cx: &mut TestAppContext) {
    let dir = temp("options-sheet");
    let mut app = open(cx, 1000.0, &dir);
    let header = app.cx.debug_bounds("page-header").unwrap();
    for (words, inside) in [
        ("rename account", "options-save"),
        ("reconcile", "reconcile-figures"),
    ] {
        app.cx.simulate_keystrokes("ctrl-k");
        app.cx.simulate_input(words);
        app.cx.simulate_keystrokes("enter");
        app.settle();
        let sheet = app.cx.debug_bounds("account-sheet").expect("the sheet");
        assert!(sheet.size.width >= px(420.0), "{words}: {sheet:?}");
        assert!(sheet.bottom() <= px(1000.0) && sheet.left() > header.left());
        assert!(app.cx.debug_bounds(inside).is_some(), "{words}");
        assert_eq!(app.cx.debug_bounds("page-header"), Some(header));
        if words == "reconcile" {
            assert!(app.cx.debug_bounds("reconcile-items-row-0").is_some());
        }
        app.cx.simulate_keystrokes("escape");
        app.settle();
        assert!(app.cx.debug_bounds("account-sheet").is_none(), "{words}");
    }
    // Finished rather than cancelled, by key and by pointer: the keys work on the page again.
    for by in ["key", "pointer"] {
        app.cx.simulate_keystrokes("ctrl-k");
        app.cx.simulate_input("reconcile");
        app.cx.simulate_keystrokes("enter");
        app.settle();
        let done = ["options-save", "options-other"]
            .into_iter()
            .find(|b| app.cx.debug_bounds(b).is_some())
            .expect("Done, or the difference to record");
        if by == "key" && done == "options-save" {
            app.cx.simulate_keystrokes("ctrl-enter");
        } else {
            app.click(done);
        }
        app.settle();
        assert!(app.cx.debug_bounds("account-sheet").is_none(), "{by}");
        let before = app.events("account_favorite").len();
        app.cx.simulate_keystrokes("f");
        app.settle();
        assert_eq!(app.events("account_favorite").len(), before + 1, "{by}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Choosing an item in Account options opens its sheet over the account page itself, from the
/// button's menu and from the palette. The page keeps its place beneath; Esc closes the sheet.
#[gpui::test]
fn an_account_options_sheet_opens_over_the_account_page(cx: &mut TestAppContext) {
    let dir = temp("options-sheet");
    let mut app = open(cx, 1000.0, &dir);
    let header = app.cx.debug_bounds("page-header").unwrap();
    for from in ["the menu", "the palette"] {
        if from == "the menu" {
            // Rename… is its first item.
            app.click("account-options");
            app.cx.simulate_keystrokes("home enter");
        } else {
            app.cx.simulate_keystrokes("ctrl-k");
            app.cx.simulate_input("rename account");
            app.cx.simulate_keystrokes("enter");
        }
        app.settle();
        let chosen = app.events("account_option");
        assert_eq!(chosen.last().unwrap()["task"], "Rename", "from {from}");
        let sheet = app
            .cx
            .debug_bounds("account-sheet")
            .unwrap_or_else(|| panic!("Rename opens its sheet from {from}"));
        assert!(sheet.left() > header.left() && sheet.bottom() <= px(1000.0));
        assert!(app.cx.debug_bounds("options-save").is_some());
        assert_eq!(app.cx.debug_bounds("page-header"), Some(header));
        app.cx.simulate_keystrokes("escape");
        app.settle();
        assert!(app.cx.debug_bounds("account-sheet").is_none());
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// purser#1673: the forecast range a person picks is there on the next visit and after a
/// restart, one for the accounts that open with a forecast and one for the rest.
#[gpui::test]
fn the_forecast_range_is_remembered(cx: &mut TestAppContext) {
    let dir = temp("forecast");
    {
        let mut app = open(cx, 1400.0, &dir);
        assert_eq!(app.forecast(), Some(30), "checking's default");
        app.click("chart-balance-forecast-365");
        assert_eq!(app.forecast(), Some(365));
        // A credit card opens with a forecast too: the same choice. A brokerage account does
        // not: it keeps its own.
        app.go("syn-card", "Northwind Rewards Card");
        assert_eq!(app.forecast(), Some(365));
        app.go("syn-brokerage", "Contoso Brokerage");
        assert_eq!(app.forecast(), None);
        app.click("chart-balance-forecast-90");
        app.go("syn-ira", "Fabrikam Roth IRA");
        assert_eq!(app.forecast(), Some(90));
        // Off is a choice.
        app.go("syn-savings", "Rainy Day Savings");
        app.click("chart-balance-forecast-off");
    }
    let mut again = open(cx, 1400.0, &dir);
    assert_eq!(again.forecast(), None, "Off, after a restart");
    again.go("syn-ira", "Fabrikam Roth IRA");
    assert_eq!(again.forecast(), Some(90));
    let _ = std::fs::remove_dir_all(&dir);
}

/// View forecast asks for 30 days for that visit; it changes no choice, nor does History.
#[gpui::test]
fn a_visit_for_the_forecast_and_the_history_save_nothing(cx: &mut TestAppContext) {
    let dir = temp("forecast-visit");
    let mut app = open(cx, 1400.0, &dir);
    let history = app
        .bounds("chart-balance-history-1y")
        .map(|_| "chart-balance-history-1y")
        .unwrap_or("chart-balance-history-1m");
    app.click(history);
    assert!(
        !dir.join("account-page.toml").exists(),
        "History is not saved"
    );
    app.click("chart-balance-forecast-off");
    app.cx.update(|w, cx| {
        account::open_with_forecast("syn-savings".into(), "Rainy Day Savings".into(), w, cx)
    });
    app.settle();
    assert_eq!(app.forecast(), Some(30), "this visit");
    app.go("syn-card", "Northwind Rewards Card");
    assert_eq!(app.forecast(), None, "the choice stands");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A closed account has no forecast, whatever was chosen elsewhere, and offers none. A hidden
/// one is not in the sidebar: it takes its choice once its own read says what it is.
#[gpui::test]
fn a_closed_account_has_no_forecast_and_a_hidden_one_has_its_kinds(cx: &mut TestAppContext) {
    let dir = temp("forecast-closed");
    let mut app = open(cx, 1400.0, &dir);
    app.click("chart-balance-forecast-90");
    app.go("syn-brokerage", "Contoso Brokerage");
    app.click("chart-balance-forecast-365");
    app.go("syn-closed", "Closed Savings");
    assert_eq!(app.forecast(), None);
    assert!(app.bounds("account-chart").is_some());
    assert!(app.bounds("chart-balance-forecast-30").is_none());
    app.go("syn-wallet", "Old Wallet");
    assert_eq!(app.forecast(), Some(90));
    assert!(app.bounds("chart-balance-forecast-30").is_some());
    let _ = std::fs::remove_dir_all(&dir);
}
