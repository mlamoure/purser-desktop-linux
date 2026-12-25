//! Needs attention in the window, on synthetic data: one walkthrough by keyboard only (j/k, the
//! number keys, a panel's keys, Esc, typing in a panel's field, `a`), one by pointer only
//! (chips, buttons, panel buttons, a card click as the agent's anchor). The model's own tests
//! (`attention_model.rs`) cover every type and decision; the desktop suite repeats the
//! essentials on real desktops.

use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext};
use gpui_component::Root;
use purser_desktop::commands;
use purser_desktop::config::{Config, StartPage};
use purser_desktop::nav::Route;
use purser_desktop::pages::attention::AttentionPage;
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
    // One file per test: two tests writing to one would spoil each other's lines.
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    let report = std::env::temp_dir().join(format!(
        "purser-attention-test-{}-{}.jsonl",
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
        start: Some(StartPage::Route(Route::NeedsAttention { type_key: None })),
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

    fn click(&mut self, selector: &str) {
        let selector: &'static str = Box::leak(selector.to_string().into_boxed_str());
        let b = self
            .cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("nothing drawn as {selector:?}"));
        self.cx.simulate_click(b.center(), Modifiers::none());
        self.cx.run_until_parked();
    }

    fn page(&mut self) -> Entity<AttentionPage> {
        let shell = self.shell.clone();
        self.cx.update(|_, cx| {
            shell
                .read(cx)
                .page_view()
                .downcast::<AttentionPage>()
                .expect("the Needs attention page")
        })
    }

    fn selected(&mut self) -> Option<String> {
        let page = self.page();
        self.cx.update(|_, cx| page.read(cx).selected_key())
    }

    fn panel_open(&mut self) -> bool {
        let page = self.page();
        self.cx
            .update(|_, cx| page.read(cx).model().panel.is_some())
    }

    fn has(&mut self, key: &str) -> bool {
        let page = self.page();
        self.cx
            .update(|_, cx| page.read(cx).cards().iter().any(|c| c.key == key))
    }

    fn card_status(&mut self, key: &str) -> Option<String> {
        let page = self.page();
        self.cx.update(|_, cx| {
            page.read(cx)
                .cards()
                .into_iter()
                .find(|c| c.key == key)
                .and_then(|c| c.status)
        })
    }

    fn heading_lines(&mut self, ty: &str) -> Vec<String> {
        let page = self.page();
        let key = format!("h:{ty}");
        self.cx.update(|_, cx| {
            page.read(cx)
                .cards()
                .into_iter()
                .find(|c| c.key == key)
                .map(|c| c.lines.into_iter().map(|l| l.text).collect())
                .unwrap_or_default()
        })
    }

    fn focus_on(&mut self) -> (bool, bool) {
        let page = self.page();
        self.cx.update(|window, cx| {
            let p = page.read(cx);
            (p.list_focused(window), p.panel_focused(window))
        })
    }

    fn page_focused(&mut self) -> bool {
        let shell = self.shell.clone();
        self.cx
            .update(|window, cx| shell.read(cx).page_focus(cx).contains_focused(window, cx))
    }

    fn sidebar_count(&mut self) -> Option<u32> {
        let shell = self.shell.clone();
        self.cx
            .update(|_, cx| shell.read(cx).state().read(cx).session.attention)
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
}

impl Drop for App<'_> {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.report);
    }
}

#[gpui::test]
fn keyboard_only_walkthrough(cx: &mut TestAppContext) {
    let mut app = open(cx);
    assert_eq!(
        app.shell.read_with(app.cx, |s, cx| s.route(cx)),
        Route::NeedsAttention { type_key: None }
    );
    assert!(app.page_focused());
    // The summary landed, and the sidebar's count is the page's.
    let summary = app.events("attention_summary");
    let counted = summary.last().unwrap_or_else(|| {
        panic!(
            "no attention_summary event; the report: {:?}",
            std::fs::read_to_string(&app.report)
        )
    })["counted"]
        .as_u64();
    assert_eq!(app.sidebar_count().map(u64::from), counted);
    assert_eq!(app.selected().as_deref(), Some("h:late_bills"));

    // j moves to the first late bill; 1 is its first button: Find payment opens its panel.
    app.keys("j");
    assert_eq!(app.selected().as_deref(), Some("b:syn-bill-electric"));
    app.keys("1");
    assert!(app.panel_open());
    assert_eq!(app.focus_on(), (false, true), "the panel has the focus");
    // In the panel: j to the second bank transaction, Enter compares, Esc closes.
    app.keys("j enter");
    app.keys("escape");
    assert!(!app.panel_open());
    assert_eq!(
        app.focus_on(),
        (true, false),
        "Esc hands the focus back to the list"
    );
    // Again, and link the first one: 1 is the panel's Link this payment.
    app.keys("1 enter 1");
    assert!(!app.has("b:syn-bill-electric"));
    assert!(
        app.heading_lines("late_bills")
            .contains(&"Lucerne Utilities is linked to its bank transaction.".to_string())
    );
    let before = app.sidebar_count().unwrap();

    // The tax bill: Mark paid, Tab into the amount, type a new one (digits are text there,
    // not number keys), Enter submits.
    app.keys("j");
    assert_eq!(app.selected().as_deref(), Some("b:syn-bill-tax"));
    app.keys("1");
    assert!(app.panel_open());
    app.keys("tab ctrl-a 9 9 . 5 enter");
    assert!(!app.panel_open(), "the settle went through");
    assert!(
        app.heading_lines("late_bills")
            .contains(&"Property tax installment is recorded: -$99.50 on Dec 5, 2026.".to_string()),
        "{:?}",
        app.heading_lines("late_bills")
    );
    assert_eq!(app.sidebar_count(), Some(before - 1), "the count follows");

    // a asks the agent about the focused item.
    app.keys("j");
    let key = app.selected().unwrap();
    app.keys("a");
    let (kind, label) = app.question().expect("asked");
    assert_eq!(kind, AskKind::Ask);
    assert!(label.starts_with("Needs attention: "), "{label}");
    let _ = key;

    // End goes to the last card (Done for you); 1 sends it to review.
    app.keys("escape end");
    assert_eq!(app.selected().as_deref(), Some("d:syn-auto-1"));
    app.keys("1");
    assert!(
        app.heading_lines("confirmed_automatically")
            .contains(&"Sent back for your review.".to_string())
    );
    let presses = app.events("attention_action");
    assert!(
        presses
            .iter()
            .any(|e| e["path"] == "/matching/syn-auto-1/review")
    );
}

#[gpui::test]
fn pointer_only_walkthrough(cx: &mut TestAppContext) {
    let mut app = open(cx);
    // The Possible transfers chip shows that type only.
    let page = app.page();
    let chip = app.cx.update(|_, cx| {
        page.read(cx)
            .model()
            .chips()
            .iter()
            .position(|c| c.key.as_deref() == Some("possible_transfers"))
            .unwrap()
    });
    app.click(&format!("attention-chip-{chip}"));
    assert!(app.has("s:syn-pair-1"));
    assert!(!app.has("b:syn-bill-electric"));

    // Link as transfer… opens the link options; its own button links.
    app.click("act s:syn-pair-1 Link as transfer…");
    assert!(app.panel_open());
    app.click("panel s:syn-pair-1 Link as transfer");
    assert!(!app.panel_open());
    assert!(!app.has("s:syn-pair-1"));

    // Back to All; Recommendations: Dismiss all asks first.
    app.click("attention-chip-0");
    let chip = app.cx.update(|_, cx| {
        page.read(cx)
            .model()
            .chips()
            .iter()
            .position(|c| c.key.as_deref() == Some("recommended_schedules"))
            .unwrap()
    });
    app.click(&format!("attention-chip-{chip}"));
    app.click("act h:recommended_schedules Dismiss all");
    assert!(app.panel_open());
    app.click("panel h:recommended_schedules Dismiss all");
    assert_eq!(
        app.card_status("h:recommended_schedules").as_deref(),
        Some("Dismissed 1.")
    );

    // A clicked card is the agent's anchor.
    app.click("attention-chip-0");
    app.click("attention-card b:syn-bill-tax");
    assert_eq!(app.selected().as_deref(), Some("b:syn-bill-tax"));
    app.click("agent-ask");
    let (_, label) = app.question().expect("asked");
    assert!(label.contains("Property tax installment"), "{label}");

    // The header's Bills & income goes there.
    app.click("attention-bills");
    assert_eq!(
        app.shell.read_with(app.cx, |s, cx| s.route(cx)),
        Route::BillsAndIncome
    );
}

/// Find payment offers the bank's text to the schedule in a field under the list's heading: the
/// person cuts it to what stays the same, and Enter (or Add) sends what the field holds
/// (purser#1622).
#[gpui::test]
fn a_found_payment_offers_its_bank_text_to_change(cx: &mut TestAppContext) {
    let mut app = open(cx);
    app.keys("j 1 enter 1");
    let offer = "offer syn-bill-electric syn-sched-1";
    app.click(&format!("{offer}-text"));
    // An emptied field cannot be added.
    app.keys("ctrl-a backspace enter");
    assert!(app.events("bank_text_added").is_empty());
    // j, k and the digits are text here, not the list's keys.
    app.keys("l u c e r n e space j k 1");
    app.click(&format!("{offer}-add"));
    assert_eq!(app.events("bank_text_added").len(), 1);
    assert!(
        app.heading_lines("late_bills")
            .contains(&"Lucerne Utilities now also matches the bank text lucerne jk1.".to_string()),
        "{:?}",
        app.heading_lines("late_bills")
    );
    assert_eq!(app.focus_on(), (true, false), "back to the list");
}

/// Enter in the offer's field adds the text and nothing else: the card selected in the list, a
/// late bill that Enter opens, stays closed (purser#1622).
#[gpui::test]
fn enter_in_an_offered_bank_text_only_adds_it(cx: &mut TestAppContext) {
    let mut app = open(cx);
    app.keys("j 1 enter 1");
    app.keys("j");
    assert_eq!(app.selected().as_deref(), Some("b:syn-bill-tax"));
    app.click("offer syn-bill-electric syn-sched-1-text");
    assert_eq!(app.selected().as_deref(), Some("b:syn-bill-tax"));
    // Up and Down are the field's too.
    app.keys("down up down");
    assert_eq!(app.selected().as_deref(), Some("b:syn-bill-tax"));
    app.keys("enter");
    assert_eq!(app.events("bank_text_added").len(), 1);
    assert!(app.events("item_opened").is_empty());
    assert_eq!(
        app.shell.read_with(app.cx, |s, cx| s.route(cx)),
        Route::NeedsAttention { type_key: None },
        "still here"
    );
}

/// No thanks takes the offer away and leaves the match.
#[gpui::test]
fn an_offered_bank_text_can_be_declined(cx: &mut TestAppContext) {
    let mut app = open(cx);
    app.keys("j 1 enter 1");
    let offer = "offer syn-bill-electric syn-sched-1";
    app.click(&format!("{offer}-close"));
    assert!(app.events("bank_text_added").is_empty());
    assert!(
        app.cx
            .debug_bounds(Box::leak(format!("{offer}-add").into_boxed_str()))
            .is_none(),
        "the offer is gone"
    );
    assert_eq!(app.focus_on(), (true, false), "back to the list");
}

/// The Ask popover's mode as the key that opened it (`a` asks, `c` has it change).
fn ask_kind(mode: purser_desktop::agent::api::Mode) -> AskKind {
    match mode {
        purser_desktop::agent::api::Mode::Change => AskKind::Change,
        _ => AskKind::Ask,
    }
}

/// N6: a late bill's name is a link that opens it, as Enter does.
#[gpui::test]
fn a_late_bills_name_opens_it(cx: &mut TestAppContext) {
    let mut app = open(cx);
    app.cx.update(|window, cx| window.draw(cx).clear(cx));
    let index = app
        .page()
        .read_with(app.cx, |p, _| p.cards())
        .iter()
        .position(|c| c.key == "b:syn-bill-electric")
        .expect("the synthetic late bill");
    app.click(&format!("attention-open-{index}"));
    assert!(
        matches!(
            app.shell.read_with(app.cx, |s, cx| s.route(cx)),
            Route::Account { .. }
        ),
        "the bill's account opens"
    );
}

#[gpui::test]
fn a_suggested_schedules_payee_completes_from_the_ledger(cx: &mut TestAppContext) {
    let mut app = open(cx);
    app.cx
        .simulate_resize(gpui::size(gpui::px(1600.0), gpui::px(3200.0)));
    app.cx.run_until_parked();
    let page = app.page();
    let chip = app.cx.update(|_, cx| {
        let chips = page.read(cx).model().chips();
        chips
            .iter()
            .position(|c| c.key.as_deref() == Some("recommended_schedules"))
            .unwrap()
    });
    app.click(&format!("attention-chip-{chip}"));
    app.cx.update(|window, cx| window.draw(cx).clear(cx));
    app.click("act s:syn-sched-sugg-1 Edit first");
    app.cx.update(|window, cx| window.draw(cx).clear(cx));
    app.click("suggestion-payee");
    app.keys("ctrl-a backspace");
    app.cx.simulate_input("cont");
    app.cx
        .executor()
        .advance_clock(purser_desktop::kit::payee_field::PAUSE);
    app.cx.run_until_parked();
    app.cx.update(|window, cx| window.draw(cx).clear(cx));
    assert!(app.cx.debug_bounds("payee-option-0").is_some());
    app.click("payee-option-0");
    app.cx.update(|window, cx| window.draw(cx).clear(cx));
    assert!(app.cx.debug_bounds("payee-option-0").is_none());
    app.keys("ctrl-enter");
    let left = app.cx.update(|_, cx| page.read(cx).model().errors.clone());
    assert!(
        left.is_empty(),
        "the edited schedule was accepted: {left:?}"
    );
}
