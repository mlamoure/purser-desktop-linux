//! In-process walkthroughs of the Overview (issue #9) on synthetic data, through GPUI's test
//! platform: what each part reads and says (every figure the read's), then keyboard only, then
//! pointer only. The desktop suite repeats the essentials on real desktops through the
//! accessibility tree.
//!
//! Synthetic data: the ledger day is Dec 13, 2026 (the synthetic chart reads); Coming up has
//! four expected rows and Everyday Checking's forecast line; Needs attention's first tab is
//! Late bills (two bills).

use gpui::{Entity, Focusable as _, Modifiers, TestAppContext, VisualTestContext};
use gpui_component::Root;
use purser_desktop::commands;
use purser_desktop::config::{Config, StartPage};
use purser_desktop::nav::Route;
use purser_desktop::pages::attention::AttentionPage;
use purser_desktop::pages::overview::OverviewPage;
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
        "purser-overview-test-{}-{}.jsonl",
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
        start: Some(StartPage::Route(Route::Overview)),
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

    /// Click an element's centre, scrolling the page with the wheel until it is on screen.
    fn click(&mut self, selector: &str) {
        let selector: &'static str = Box::leak(selector.to_string().into_boxed_str());
        for _ in 0..20 {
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

    fn drawn(&mut self, selector: &'static str) -> bool {
        self.cx.update(|window, cx| window.draw(cx).clear(cx));
        self.cx.debug_bounds(selector).is_some()
    }

    fn route(&mut self) -> Route {
        let shell = self.shell.clone();
        self.cx.update(|_, cx| shell.read(cx).route(cx))
    }

    fn page(&mut self) -> Entity<OverviewPage> {
        let shell = self.shell.clone();
        self.cx.update(|_, cx| {
            shell
                .read(cx)
                .page_view()
                .downcast::<OverviewPage>()
                .expect("the Overview is shown")
        })
    }

    fn attention(&mut self) -> Entity<AttentionPage> {
        let page = self.page();
        self.cx.update(|_, cx| page.read(cx).attention().clone())
    }

    /// The Needs attention card's entries (card keys) and its selected tab.
    fn preview(&mut self) -> (Option<String>, Vec<String>) {
        let a = self.attention();
        self.cx.update(|_, cx| {
            let a = a.read(cx);
            (
                a.preview_tab(),
                a.cards().into_iter().map(|c| c.key).collect(),
            )
        })
    }

    fn labels(&mut self) -> (Vec<String>, Vec<String>) {
        let page = self.page();
        self.cx.update(|_, cx| page.read(cx).list_labels())
    }

    /// Which of the page's parts has the focus.
    fn focused(&mut self) -> &'static str {
        let page = self.page();
        self.cx.update(|window, cx| {
            let p = page.read(cx);
            if p.net_worth().focus_handle(cx).contains_focused(window, cx) {
                "net-worth"
            } else if p
                .spending()
                .is_some_and(|s| s.focus_handle(cx).contains_focused(window, cx))
            {
                "spending"
            } else if p.attention().focus_handle(cx).contains_focused(window, cx) {
                "attention"
            } else if p.coming_focused(window, cx) {
                "coming"
            } else if p.recent_focused(window, cx) {
                "recent"
            } else {
                "other"
            }
        })
    }

    fn question(&mut self) -> Option<(AskKind, String)> {
        let shell = self.shell.clone();
        self.cx.update(|_, cx| {
            shell.read(cx).question(cx).map(|(m, label)| {
                (
                    match m {
                        purser_desktop::agent::api::Mode::Change => AskKind::Change,
                        _ => AskKind::Ask,
                    },
                    label,
                )
            })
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

    /// Tab until `part` has the focus (at most 40 presses).
    fn tab_to(&mut self, part: &str) -> usize {
        for n in 0..40 {
            if self.focused() == part {
                return n;
            }
            self.keys("tab");
        }
        panic!("Tab never reached {part}");
    }
}

impl Drop for App<'_> {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.report);
    }
}

#[gpui::test]
fn every_part_shows_the_servers_figures(cx: &mut TestAppContext) {
    let mut app = open(cx);
    assert_eq!(app.route(), Route::Overview);
    // Both charts read through the chart kit; Spending asks for the month to the ledger day,
    // the five largest categories, as the web card does.
    let charts = app.events("chart_loaded");
    assert!(charts.iter().any(|c| c["chart"] == "net-worth"));
    let spending = charts
        .iter()
        .find(|c| c["chart"] == "spending")
        .expect("the Spending chart loaded");
    assert_eq!(
        spending["path"],
        "/charts/spending?start=2026-12-01&end=2026-12-13&limit=5"
    );
    let page = app.page();
    let (title, line) = app.cx.update(|_, cx| {
        let s = page.read(cx).spending().expect("spending").read(cx);
        (s.title().map(String::from), s.line().map(String::from))
    });
    assert_eq!(title.as_deref(), Some("Spending in December"));
    // The budget line is the one active budget's status, as the server sent it.
    assert_eq!(
        line.as_deref(),
        Some("Budget: $1,617.42 of $2,400.00, $782.58 left")
    );
    assert!(
        app.drawn("page-sync-now"),
        "a live connection offers Sync now"
    );
    let feed = app.cx.update(|_, cx| page.read(cx).feed_words());
    assert!(
        feed.as_deref()
            .is_some_and(|f| f.starts_with("Bank feed synced ")),
        "{feed:?}"
    );

    // Coming up: soonest first, a transfer from its outgoing side, an estimate marked, then
    // Everyday Checking's forecast line from its balance chart read.
    let (coming, recent) = app.labels();
    assert_eq!(
        coming,
        [
            "December 16, 2026, Fabrikam Power, Everyday Checking, estimated minus $95.00",
            "December 20, 2026, Transfer to Rainy Day Savings, Everyday Checking, minus $250.00",
            "December 31, 2026, Woodgrove Payroll, Everyday Checking, plus $3,100.00",
            "January 1, 2027, Contoso Property Management, Everyday Checking, minus $1,450.00",
            "Everyday Checking falls below its minimum balance of $2,000.00 on Dec 18, 2026, \
             lowest $1,819.16 on Dec 18, 2026.",
        ]
    );
    // The line's figures are the read's (charts/synthetic/balance.json).
    let read: serde_json::Value =
        serde_json::from_str(include_str!("../src/charts/synthetic/balance.json")).unwrap();
    assert_eq!(read["tiles"]["lowest"]["value"], "1819.1600");
    assert_eq!(read["alerts"][0]["threshold"], "2000.0000");

    // Recent transactions: the split's main line, Needs review, a transfer, pending.
    assert_eq!(
        recent[0],
        "December 13, 2026, Northwind Grocers, Groceries, Everyday Checking, minus $96.42, pending"
    );
    assert_eq!(
        recent[1],
        "December 12, 2026, Tailspin Market, Groceries +1. Split into 2 lines: \
         Groceries minus $80.00, 67%; Utilities minus $40.00, 33%; \
         Paid from Northwind Rewards Card minus $120.00, Northwind Rewards Card, minus $120.00"
    );
    assert!(
        recent[2].contains("Contoso Coffee, Needs review"),
        "{}",
        recent[2]
    );
    assert_eq!(
        recent[3],
        "December 10, 2026, Transfer to Rainy Day Savings, Transfer, Everyday Checking, minus $200.00"
    );

    // Needs attention: the first tab is the most urgent type; its help line, its items, and
    // what was done for the person at the bottom.
    let (tab, cards) = app.preview();
    assert_eq!(tab.as_deref(), Some("late_bills"));
    assert_eq!(
        cards,
        [
            "h:late_bills",
            "b:syn-bill-electric",
            "b:syn-bill-tax",
            "done:confirmed_automatically"
        ]
    );
}

#[gpui::test]
fn keyboard_only_walkthrough(cx: &mut TestAppContext) {
    let mut app = open(cx);
    // The page opens on its first part.
    assert_eq!(app.focused(), "net-worth");
    app.keys("a");
    let (kind, label) = app.question().expect("asked about the focused day");
    assert_eq!(kind, AskKind::Ask);
    assert!(label.starts_with("Net worth: "), "{label}");
    app.keys("escape");

    // Tab reaches every part in the page's order.
    let to_attention = app.tab_to("attention");
    let to_spending = app.tab_to("spending");
    let to_coming = app.tab_to("coming");
    let to_recent = app.tab_to("recent");
    assert!(to_attention > 0 && to_spending > 0 && to_coming > 0 && to_recent > 0);
    // A part that takes the focus below the fold comes into view.
    let row = app
        .cx
        .debug_bounds("overview-recent-0")
        .expect("a recent row");
    let height = app.cx.update(|window, _| window.viewport_size().height);
    assert!(
        row.top() >= gpui::px(0.) && row.bottom() <= height,
        "Recent transactions scrolled into view: {row:?} in {height:?}"
    );

    // Coming up: j/k move; the focused row is the anchor; Enter opens its account.
    app.keys("shift-tab");
    while app.focused() != "coming" {
        app.keys("shift-tab");
    }
    app.keys("home j a");
    assert_eq!(
        app.question(),
        Some((
            AskKind::Ask,
            "Transaction · Transfer to Rainy Day Savings · −$250.00 · Dec 20, 2026".into()
        ))
    );
    app.keys("escape k c");
    assert_eq!(
        app.question(),
        Some((
            AskKind::Change,
            "Scheduled item · Fabrikam Power · Dec 16, 2026".into()
        ))
    );
    // The anchor names the occurrence the row is (its schedule's read): an override moved it
    // from its Dec 15 slot to the 16th.
    let asked = app.last("agent_ask");
    assert_eq!(asked["target"]["kind"], "schedule_item", "{asked}");
    assert_eq!(asked["target"]["schedule_id"], "syn-sched-power");
    assert_eq!(asked["target"]["occurrence_date"], "2026-12-15");
    app.keys("escape j j a");
    let asked = app.last("agent_ask");
    assert_eq!(asked["target"]["schedule_id"], "syn-sched-pay", "{asked}");
    assert_eq!(asked["target"]["occurrence_date"], "2026-12-31");
    app.keys("escape home k");
    app.keys("escape enter");
    assert_eq!(
        app.route(),
        Route::Account {
            id: "syn-checking".into(),
            name: "Everyday Checking".into()
        }
    );
    assert_eq!(app.last("item_opened")["list"], "Coming");

    // Back on the Overview (the palette's "Overview"), into Needs attention: the number keys
    // press the focused item's buttons, as on the page.
    app.keys("ctrl-k");
    app.cx.simulate_input("Overview");
    app.keys("enter");
    assert_eq!(app.route(), Route::Overview);
    app.tab_to("attention");
    app.keys("home j 1");
    let pressed = app.last("attention_press");
    assert_eq!(pressed["card"], "b:syn-bill-electric");
    app.keys("escape");
    // The last entry, Done for you, opens the page on its type.
    app.keys("end 1");
    assert_eq!(
        app.route(),
        Route::NeedsAttention {
            type_key: Some("confirmed_automatically".into())
        }
    );
    let shown = {
        let shell = app.shell.clone();
        app.cx.update(|_, cx| {
            let page = shell
                .read(cx)
                .page_view()
                .downcast::<AttentionPage>()
                .expect("Needs attention");
            page.read(cx).model().selected.clone()
        })
    };
    assert_eq!(shown.as_deref(), Some("confirmed_automatically"));
}

#[gpui::test]
fn pointer_only_walkthrough(cx: &mut TestAppContext) {
    let mut app = open(cx);
    // A Needs attention tab, by click: the card shows that type.
    app.click("attention-tab-1");
    let (tab, cards) = app.preview();
    assert_eq!(tab.as_deref(), Some("unmatched_entries"));
    assert!(cards.contains(&"e:syn-entry-1".to_string()), "{cards:?}");

    // The unvested scenario opens and closes.
    app.click("overview-unvested-toggle");
    app.click("overview-unvested-toggle");

    // Sync now syncs every connection and says what it brought.
    app.click("page-sync-now");
    let sync = app.last("sync_now");
    assert!(
        sync["result"]
            .as_str()
            .is_some_and(|r| r.contains("connection synced")),
        "{sync}"
    );

    // A recent transaction opens its account.
    app.click("overview-recent-2");
    assert_eq!(
        app.route(),
        Route::Account {
            id: "syn-checking".into(),
            name: "Everyday Checking".into()
        }
    );
    app.click("nav-0");
    assert_eq!(app.route(), Route::Overview);

    // Coming up's Bills & income.
    app.click("overview-bills");
    assert_eq!(app.route(), Route::BillsAndIncome);
}

#[gpui::test]
fn recent_keeps_the_selected_row_in_view_on_a_short_window(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let height = gpui::px(600.);
    app.cx.simulate_resize(gpui::size(gpui::px(900.), height));
    app.cx.run_until_parked();
    app.tab_to("recent");
    let last = app.labels().1.len() - 1;
    assert!(last > 0);
    for (key, index) in [("end", last), ("home", 0)] {
        app.keys(key);
        let selector = Box::leak(format!("overview-recent-{index}").into_boxed_str());
        let row = app.cx.debug_bounds(selector).expect("recent row");
        assert!(
            row.top() >= gpui::px(0.) && row.bottom() <= height,
            "{key} should reveal row {index} at {row:?}"
        );
    }
}

/// Issue #32: Recent transactions in a list too narrow for its five columns puts the category and
/// the account under the payee, so the amount stays whole and on the card (L111).
#[gpui::test]
fn recent_keeps_its_amounts_on_the_card_in_a_narrow_window(cx: &mut TestAppContext) {
    let mut app = open(cx);
    for (width, stacked) in [
        (1600., false),
        (1000., true),
        (913., true),
        (900., true),
        (640., true),
    ] {
        app.cx
            .simulate_resize(gpui::size(gpui::px(width), gpui::px(700.)));
        app.cx.run_until_parked();
        // The app draws once more when the width calls for the other layout.
        app.cx.update(|window, cx| window.draw(cx).clear(cx));
        app.cx.run_until_parked();
        let card = app.cx.debug_bounds("overview-recent").expect("the card");
        for ix in 0..app.labels().1.len() {
            let mut at = |cell: &str| {
                let name = format!("overview-recent-{cell}{ix}");
                let selector: &'static str = Box::leak(name.into_boxed_str());
                app.cx.debug_bounds(selector)
            };
            let row = at("").expect("a recent row");
            let amount = at("amount-").expect("its amount");
            let account = at("account-").expect("its account");
            assert!(
                amount.right() <= row.right() && row.right() <= card.right(),
                "at {width}: the amount {amount:?} runs past its row {row:?} on {card:?}"
            );
            assert!(
                account.right() <= amount.left(),
                "at {width}: the account {account:?} runs into the amount {amount:?}"
            );
            if let Some(category) = at("category-") {
                assert!(
                    category.right() <= account.left() || category.bottom() <= account.top(),
                    "at {width}: the category {category:?} runs into the account {account:?}"
                );
                assert_eq!(
                    category.left() < gpui::px(PAYEE_LEFT) + row.left(),
                    stacked,
                    "at {width}: under the payee only where the columns do not fit"
                );
            }
        }
    }
}
/// Left of where a category column of its own starts: the date, the payee's least width.
const PAYEE_LEFT: f32 = 200.;

#[gpui::test]
fn a_recent_splits_card_opens_from_the_keyboard_and_on_hover(cx: &mut TestAppContext) {
    let mut app = open(cx);
    // Keyboard: Recent transactions' second row is the split; its card opens on focus.
    app.tab_to("recent");
    app.keys("home");
    assert!(!app.drawn("split-card"), "the first row is not a split");
    app.keys("j");
    app.cx.update(|w, cx| w.draw(cx).clear(cx));
    app.cx.run_until_parked();
    assert!(app.drawn("split-card"), "the focused split's card");
    app.keys("escape");
    assert!(!app.drawn("split-card"), "Esc closed it");
    assert_eq!(app.focused(), "recent", "Esc closed only the card");
    app.keys("j k");
    assert!(app.drawn("split-card"), "back on the split, its card again");

    // Pointer: from elsewhere, resting on the split's category opens the card after the delay.
    app.keys("j");
    assert!(!app.drawn("split-card"));
    let cell = app
        .cx
        .debug_bounds("overview-recent-split-1")
        .expect("the split's category");
    app.cx
        .simulate_mouse_move(cell.center(), None, Modifiers::none());
    app.cx
        .executor()
        .advance_clock(purser_desktop::pages::split_card::HOVER_OPEN);
    app.cx.run_until_parked();
    assert!(app.drawn("split-card"), "the hovered split's card");
}

/// The forecast line opens the account with the 30-day forecast it speaks of, as the web's
/// `?forecast=30` (L135).
#[gpui::test]
fn the_forecast_line_opens_the_accounts_forecast(cx: &mut TestAppContext) {
    let mut app = open(cx);
    app.tab_to("coming");
    app.keys("end enter");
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
    assert!(shown);
}

/// L112: Needs attention on the Overview holds live reads of its own, which stop with the
/// Overview's while it is out of sight.
#[gpui::test]
fn needs_attention_goes_out_of_sight_with_the_page(cx: &mut TestAppContext) {
    use purser_desktop::pages::Page as _;
    let mut app = open(cx);
    let page = app.page();
    app.cx.update(|_, cx| {
        let page = page.read(cx);
        assert_eq!(page.parts(), [page.attention().entity_id()]);
    });
}

/// A screen reader follows a list that lands with a selected row, so only the list that has the
/// focus announces one: here the Recent transactions, never the charts, Needs attention or
/// Coming up.
#[gpui::test]
fn only_the_focused_list_announces_a_selected_row(cx: &mut TestAppContext) {
    let mut app = open(cx);
    app.cx.simulate_accessibility_activation();
    let selected = |app: &mut App| -> Vec<String> {
        app.cx.update(|window, cx| window.draw(cx).clear(cx));
        app.cx.run_until_parked();
        let json = app
            .cx
            .update(|window, _| window.debug_a11y_tree_json())
            .expect("an accessibility tree");
        let tree: serde_json::Value = serde_json::from_str(&json).unwrap();
        let nodes = tree["nodes"].as_object().expect("nodes");
        nodes
            .values()
            .filter(|n| n["aria"]["role"] == "ListBoxOption" && n["aria"]["selected"] == true)
            .map(|n| n["aria"]["label"].as_str().unwrap_or_default().to_string())
            // The sidebar's current page.
            .filter(|l| !l.ends_with("current page"))
            .collect()
    };
    // A Needs attention entry is spoken by its own words; the lists by their rows' labels.
    for part in ["net-worth", "attention", "coming", "recent"] {
        app.tab_to(part);
        let said = selected(&mut app);
        assert_eq!(said.len(), 1, "{part} has the focus: {said:?}");
    }
    let (_, recent) = app.labels();
    assert_eq!(selected(&mut app), [recent[0].clone()]);
}
