//! The kit's tab row (`kit::controls::tabs`, DESIGN.md §17.4, L115) on GPUI's test platform: the
//! keys and the pointer paths, what a screen reader is told, and tabs that do not fit.

use gpui::{
    Bounds, Context, InteractiveElement as _, IntoElement, Modifiers, ParentElement as _, Pixels,
    Render, Styled as _, TestAppContext, VisualTestContext, Window, div, px, size,
};
use gpui_component::Root;
use purser_desktop::kit::controls::{self, Kind};
use purser_desktop::{appearance, commands};
use serde_json::Value;

const TABS: [(u8, &str); 5] = [
    (0, "Tokens"),
    (1, "Signed-in devices"),
    (2, "Events"),
    (3, "Ask me before"),
    (4, "UI integration"),
];
const IDS: [&str; 5] = ["row-0", "row-1", "row-2", "row-3", "row-4"];
const HINTS: [&str; 5] = ["One", "Two", "Three", "Four", "Five"];

struct Page {
    chosen: u8,
    end: bool,
}

impl Render for Page {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let row = controls::hinted_tabs(
            "row",
            &TABS,
            &HINTS,
            self.chosen,
            controls::chosen(cx, |p: &mut Self, v, _, cx| {
                p.chosen = v;
                cx.notify();
            }),
        );
        // The shell's key context, where Esc is bound.
        let page = div().key_context(commands::SHELL).flex().flex_col();
        page.size_full().child(if self.end {
            row.end(controls::button("end", "Show chart", Kind::Quiet))
        } else {
            row
        })
    }
}

struct Row<'a> {
    page: gpui::Entity<Page>,
    cx: &'a mut VisualTestContext,
}

/// The row in a window `width` wide, tab `chosen` chosen, a screen reader connected.
fn open(cx: &mut TestAppContext, width: f32, chosen: u8, end: bool) -> Row<'_> {
    cx.update(|cx| {
        gpui_component::init(cx);
        let bindings = commands::key_bindings(cx);
        cx.bind_keys(bindings);
        appearance::init(false, false, cx);
    });
    let slot = std::rc::Rc::new(std::cell::RefCell::new(None));
    let s = slot.clone();
    let (_, cx) = cx.add_window_view(move |window, cx| {
        let page = gpui::AppContext::new(cx, |_| Page { chosen, end });
        *s.borrow_mut() = Some(page.clone());
        Root::new(page, window, cx)
    });
    cx.simulate_resize(size(px(width), px(400.0)));
    cx.simulate_accessibility_activation();
    let page = slot.borrow().clone().unwrap();
    let mut row = Row { page, cx };
    row.settle();
    row
}

impl Row<'_> {
    fn settle(&mut self) {
        for _ in 0..4 {
            self.cx.update(|window, cx| window.draw(cx).clear(cx));
            self.cx.run_until_parked();
        }
    }

    fn chosen(&mut self) -> u8 {
        self.page.read_with(self.cx, |p, _| p.chosen)
    }

    fn bounds(&mut self, id: &'static str) -> Option<Bounds<Pixels>> {
        self.cx.debug_bounds(id)
    }

    fn click(&mut self, id: &'static str) {
        let at = self.bounds(id).unwrap_or_else(|| panic!("no {id}"));
        self.cx.simulate_click(at.center(), Modifiers::none());
        self.settle();
    }

    fn press(&mut self, key: &'static str) {
        let keystroke = gpui::Keystroke::parse(key).unwrap();
        self.cx.simulate_event(gpui::KeyDownEvent {
            keystroke: keystroke.clone(),
            is_held: false,
            prefer_character_input: false,
        });
        self.cx.simulate_event(gpui::KeyUpEvent { keystroke });
        self.settle();
    }

    /// The tabs a person sees whole, by where they are drawn: they stand between the row's start
    /// and "N more", or the window's edge.
    fn shown(&mut self) -> Vec<usize> {
        let edge = self.cx.update(|w, _| w.viewport_size().width);
        let edge = self.bounds("row-more").map_or(edge, |b| b.left());
        (0..TABS.len())
            .filter(|&ix| {
                let b = self.bounds(IDS[ix]).expect("every tab stays in the list");
                b.left() >= px(0.0) && b.right() <= edge
            })
            .collect()
    }

    fn nodes(&mut self) -> Vec<Value> {
        self.settle();
        let json = self
            .cx
            .update(|window, _| window.debug_a11y_tree_json())
            .expect("an accessibility tree");
        let tree: Value = serde_json::from_str(&json).unwrap();
        let nodes = tree["nodes"].as_object().expect("nodes").clone();
        nodes.into_values().collect()
    }

    fn named(&mut self, role: &str, label: &str) -> Value {
        let all = self.nodes();
        all.iter()
            .find(|n| n["aria"]["role"] == role && n["aria"]["label"] == label)
            .unwrap_or_else(|| panic!("no {role} {label:?} in {all:#?}"))["aria"]
            .clone()
    }
}

#[gpui::test]
fn the_keys_move_between_the_tabs_and_choose(cx: &mut TestAppContext) {
    let mut row = open(cx, 1200.0, 0, false);
    row.press("tab");
    row.press("right");
    assert_eq!(row.chosen(), 0, "moving does not choose");
    row.press("enter");
    assert_eq!(row.chosen(), 1);
    row.press("left");
    row.press("left");
    row.press("space");
    assert_eq!(row.chosen(), 4, "the arrows wrap");
    row.press("home");
    row.press("enter");
    assert_eq!(row.chosen(), 0);
}

#[gpui::test]
fn a_click_chooses_and_a_screen_reader_hears_which_is_chosen(cx: &mut TestAppContext) {
    let mut row = open(cx, 1200.0, 0, false);
    assert!(row.bounds("row-more").is_none(), "every tab fits");
    let before: Vec<_> = IDS.iter().map(|id| row.bounds(id)).collect();
    for (ix, (value, label)) in TABS.iter().enumerate() {
        row.click(IDS[ix]);
        assert_eq!(row.chosen(), *value);
        for (_, other) in TABS {
            let on = row.named("Tab", other)["selected"].as_bool() == Some(true);
            assert_eq!(on, other == *label, "{other} while {label} is chosen");
        }
    }
    let after: Vec<_> = IDS.iter().map(|id| row.bounds(id)).collect();
    assert_eq!(before, after, "choosing a tab moves none of them");
}

#[gpui::test]
fn a_hint_shows_under_the_tab_the_keyboard_is_on(cx: &mut TestAppContext) {
    let mut row = open(cx, 1200.0, 0, false);
    assert!(row.bounds("tab-hint").is_none());
    row.press("tab");
    row.press("right");
    let (hint, tab) = (
        row.bounds("tab-hint").unwrap(),
        row.bounds("row-1").unwrap(),
    );
    assert!(hint.top() >= tab.bottom() && hint.left() == tab.left());
    row.click("row-2");
    assert!(row.bounds("tab-hint").is_none(), "a click shows no card");
}

#[gpui::test]
fn tabs_that_do_not_fit_are_counted_and_listed(cx: &mut TestAppContext) {
    let mut row = open(cx, 1200.0, 0, false);
    let full = row.bounds("row-4").unwrap().right();

    // Exactly enough room, then a pixel less.
    row.cx.simulate_resize(size(full, px(400.0)));
    row.settle();
    assert_eq!(row.shown(), [0, 1, 2, 3, 4]);
    assert!(row.bounds("row-more").is_none());
    row.cx.simulate_resize(size(full - px(1.0), px(400.0)));
    row.settle();
    let shown = row.shown();
    assert!(shown.len() < 5 && shown[0] == 0, "{shown:?}");
    let hidden = 5 - shown.len();
    let name = |n: usize| match n {
        1 => "1 more tab".to_string(),
        n => format!("{n} more tabs"),
    };
    row.named("Button", &name(hidden));

    // The menu lists the ones not shown; choosing one shows it.
    row.click("row-more");
    assert!(row.bounds("menu-row-4").is_some());
    assert!(
        row.bounds("menu-row-0").is_none(),
        "a shown tab is not listed"
    );
    row.click("menu-row-4");
    assert_eq!(row.chosen(), 4);
    assert!(row.bounds("more-tabs").is_none(), "the menu closed");
    let shown = row.shown();
    assert!(shown.contains(&4), "the chosen tab is in view: {shown:?}");

    // Narrower than the chosen tab: it is all there is, inside the window; wider, whole again.
    let whole = row.bounds("row-4").unwrap().size.width;
    row.cx.simulate_resize(size(px(150.0), px(400.0)));
    row.settle();
    assert_eq!(row.shown(), [4]);
    assert!(row.bounds("row-4").unwrap().size.width < whole);
    row.cx.simulate_resize(size(px(260.0), px(400.0)));
    row.settle();
    assert_eq!(row.shown(), [4]);
    assert_eq!(row.bounds("row-4").unwrap().size.width, whole);

    // Wide again, every tab is back.
    row.cx.simulate_resize(size(px(1200.0), px(400.0)));
    row.settle();
    assert_eq!(row.shown(), [0, 1, 2, 3, 4]);
    assert!(row.bounds("row-more").is_none());
}

#[gpui::test]
fn the_keys_reach_a_tab_that_is_not_shown(cx: &mut TestAppContext) {
    let mut row = open(cx, 360.0, 0, false);
    assert!(!row.shown().contains(&4));
    row.press("tab");
    row.press("end");
    let shown = row.shown();
    assert!(
        shown.contains(&4),
        "the row follows the keyboard: {shown:?}"
    );
    assert_eq!(row.chosen(), 0);
    row.press("enter");
    assert_eq!(row.chosen(), 4);

    // The menu by keyboard: Tab to it, Enter, the second item.
    row.press("tab");
    row.press("enter");
    assert!(row.bounds("more-tabs").is_some());
    row.press("down");
    row.press("enter");
    assert_eq!(row.chosen(), 1);
    assert!(
        row.bounds("more-tabs").is_none(),
        "choosing closes the menu"
    );
    assert!(row.shown().contains(&1));
    // Esc closes it with nothing chosen.
    row.press("enter");
    assert!(row.bounds("more-tabs").is_some());
    row.press("escape");
    assert!(row.bounds("more-tabs").is_none());
    assert_eq!(row.chosen(), 1);
}

#[gpui::test]
fn a_control_at_the_rows_end_keeps_its_room(cx: &mut TestAppContext) {
    let mut row = open(cx, 480.0, 4, true);
    let end = row.bounds("end").unwrap();
    assert_eq!(end.right(), px(480.0));
    let more = row.bounds("row-more").unwrap();
    assert!(more.right() <= end.left(), "{more:?} under {end:?}");
    assert!(row.shown().contains(&4));
}
