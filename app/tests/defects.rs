//! Fixes from the Linux review (#81, the `defects` round), checked through GPUI's test platform
//! on synthetic data: what a screen reader is told about a control (its role, whether it is
//! selected or pressed) and the words and paths a person meets.

use gpui::{Modifiers, TestAppContext, VisualTestContext};
use gpui_component::Root;
use purser_desktop::config::{Config, StartPage};
use purser_desktop::nav::Route;
use purser_desktop::shell;
use serde_json::Value;

/// The app in synthetic mode on `start`, with a screen reader connected.
fn open(cx: &mut TestAppContext, start: StartPage) -> &mut VisualTestContext {
    open_shell(cx, start).0
}

/// The same, with the shell.
fn open_shell(
    cx: &mut TestAppContext,
    start: StartPage,
) -> (&mut VisualTestContext, gpui::Entity<shell::Shell>) {
    cx.update(|cx| {
        gpui_component::init(cx);
        let bindings = purser_desktop::commands::key_bindings(cx);
        cx.bind_keys(bindings);
    });
    let config = Config {
        synthetic: true,
        synthetic_rows: 40,
        memory_secrets: true,
        watch_desktop: false,
        start: Some(start),
        ..Config::default()
    };
    let slot: std::rc::Rc<std::cell::RefCell<Option<gpui::Entity<shell::Shell>>>> =
        Default::default();
    let s = slot.clone();
    let (_, view) = cx.add_window_view(move |window, cx| {
        let shell = shell::build(config, window, cx);
        *s.borrow_mut() = Some(shell.clone());
        Root::new(shell, window, cx)
    });
    view.simulate_resize(gpui::size(gpui::px(1600.0), gpui::px(1000.0)));
    view.run_until_parked();
    view.simulate_accessibility_activation();
    settle(view);
    let shell = slot.borrow().clone().expect("the shell");
    (view, shell)
}

fn settle(cx: &mut VisualTestContext) {
    for _ in 0..3 {
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.run_until_parked();
    }
}

fn click(cx: &mut VisualTestContext, selector: &'static str) {
    cx.update(|window, cx| window.draw(cx).clear(cx));
    let target = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("nothing drawn as {selector:?}"));
    cx.simulate_click(target.center(), Modifiers::none());
    settle(cx);
}

/// The last frame's accessibility nodes.
fn nodes(cx: &mut VisualTestContext) -> Vec<Value> {
    settle(cx);
    let json = cx
        .update(|window, _| window.debug_a11y_tree_json())
        .expect("an accessibility tree");
    let tree: Value = serde_json::from_str(&json).unwrap();
    let nodes = tree["nodes"].as_object().expect("nodes").clone();
    nodes.into_values().collect()
}

/// The accessibility facts of the node whose element id is `id`.
fn node(cx: &mut VisualTestContext, id: &str) -> Value {
    let all = nodes(cx);
    all.iter()
        .find(|n| n["element_id"].as_str() == Some(&format!("Name({id:?})")))
        .map(|n| n["aria"].clone())
        .unwrap_or_else(|| {
            let ids: Vec<&str> = all
                .iter()
                .filter_map(|n| n["element_id"].as_str())
                .collect();
            panic!("no accessibility node {id:?} among {ids:?}")
        })
}

/// Whether the control is announced as pressed (a toggle that is on).
fn pressed(cx: &mut VisualTestContext, id: &str) -> bool {
    node(cx, id)["toggled"].as_str() == Some("True")
}

/// Whether the tab (or segment) named `label` is announced as the chosen one.
fn chosen_tab(cx: &mut VisualTestContext, label: &str) -> bool {
    let all = nodes(cx);
    let tab = all
        .iter()
        .find(|n| {
            n["aria"]["role"] == "Tab"
                && n["aria"]["label"].as_str().is_some_and(|l| {
                    // "Not cleared 3": the view's count after its name.
                    l.strip_prefix(label)
                        .is_some_and(|rest| rest.trim().parse::<u64>().is_ok() || rest.is_empty())
                })
        })
        .unwrap_or_else(|| panic!("no tab {label:?}"));
    tab["aria"]["selected"] == true
}

#[gpui::test]
fn the_registers_views_and_filters_follow_the_choice(cx: &mut TestAppContext) {
    let view = open(cx, StartPage::AccountNamed("Everyday Checking".into()));
    // The views are tabs, the statuses a segmented control (§17.3): chosen and announced.
    assert!(
        chosen_tab(view, "All activity"),
        "All activity starts chosen"
    );
    assert!(!chosen_tab(view, "Not cleared"));
    assert!(chosen_tab(view, "All"));
    assert!(!chosen_tab(view, "Posted"));
    click(view, "register-status-2");
    assert!(chosen_tab(view, "Posted"));
    assert!(!chosen_tab(view, "All"));
    assert!(!pressed(view, "show-voided"));
    click(view, "show-voided");
    assert!(pressed(view, "show-voided"));
    click(view, "register-views-2");
    assert!(chosen_tab(view, "Upcoming"));
    assert!(!chosen_tab(view, "All activity"));
}

/// GPUI draws a button's chosen look from `selected` and tells a screen reader from `toggled`
/// (gpui-component 0.13: `toggled` alone leaves the button looking off, finding X2). The test
/// platform draws no pixels, so every `.toggled(x)` in the app is checked to come with a
/// `.selected(x)` on the same button.
#[test]
fn every_pressed_button_is_drawn_chosen() {
    let mut missing = Vec::new();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut dirs = vec![root];
    while let Some(dir) = dirs.pop() {
        for entry in std::fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                dirs.push(path);
                continue;
            }
            // A module's own tests may name the builders in words.
            if path.extension().and_then(|e| e.to_str()) != Some("rs")
                || path.file_name().is_some_and(|n| n == "tests.rs")
            {
                continue;
            }
            let text = std::fs::read_to_string(&path).unwrap();
            let lines: Vec<&str> = text.lines().collect();
            for (i, line) in lines.iter().enumerate() {
                let Some(at) = line.find(".toggled(") else {
                    continue;
                };
                let arg = argument(&line[at + ".toggled".len()..]);
                let chosen = format!(".selected({arg})");
                let near = lines[i.saturating_sub(4)..=i]
                    .iter()
                    .any(|l| l.contains(&chosen));
                if !near {
                    missing.push(format!("{}:{}", path.display(), i + 1));
                }
            }
        }
    }
    assert!(missing.is_empty(), "toggled without selected: {missing:?}");
}

/// The text inside the parentheses that open `s`.
fn argument(s: &str) -> &str {
    let mut depth = 0;
    for (i, c) in s.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return &s[1..i];
                }
            }
            _ => {}
        }
    }
    s
}

/// S1: hiding the account on screen keeps its page (its header shows the hidden tag) instead of
/// dropping the person on the Overview. The live accounts read that follows a hide no longer
/// lists the account in the sidebar.
#[gpui::test]
fn hiding_the_account_on_screen_stays_on_it(cx: &mut TestAppContext) {
    let (view, shell) = open_shell(cx, StartPage::AccountNamed("Everyday Checking".into()));
    let on = shell.read_with(view, |s, cx| s.route(cx));
    assert!(matches!(on, Route::Account { .. }), "{on:?}");
    let state = shell.read_with(view, |s, _| s.state().clone());
    state.update(view, |st, cx| {
        for g in &mut st.session.groups {
            g.accounts.retain(|a| a.name != "Everyday Checking");
        }
        cx.notify();
    });
    settle(view);
    assert_eq!(shell.read_with(view, |s, cx| s.route(cx)), on);
}
