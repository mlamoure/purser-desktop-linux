//! Settings' layout and its sections (DESIGN.md L102–L104), through the real shell with
//! deterministic reads: the section list beside every section, what a member sees, the keys,
//! and a settings line opening its sheet. Synthetic data only.
use gpui::{Modifiers, TestAppContext, VisualTestContext};
use gpui_component::Root;
use purser_desktop::{
    commands,
    config::{Config, StartPage},
    model::Connection,
    nav::Route,
    net::NetError,
    reads::{self, OnBody, ReadSource},
    shell,
};
use serde_json::{Value, json};
use std::{cell::Cell, rc::Rc};

/// Reads for an administrator (`admin`) or a member; `refused`: on a device whose sign-in may
/// not use the administrator's role, so the server refuses the settings (issue #99).
struct Household {
    admin: bool,
    refused: bool,
    next: Cell<u64>,
}

impl ReadSource for Household {
    fn watch(&self, path: &str, on_body: OnBody, cx: &mut gpui::App) -> u64 {
        let route = path.split('?').next().unwrap_or(path);
        let value: Value = match route {
            "/auth/me" => {
                json!({"scopes": if self.admin { json!(["read", "write", "admin"]) } else { json!(["read", "write"]) },
                                 "user": {"role": if self.admin { "admin" } else { "member" }}})
            }
            "/config" => json!({"values": {"timezone": "UTC", "auto_match": "when_certain",
                "transfer_window_days": 5, "entry_match_days": 5, "attention_uncategorized_days": 90,
                "grafana_url": null, "session_ttl_days": 7, "oidc_enabled": false,
                "sync_schedule": {"preset": "daily", "hour": 6, "minute": 30}, "feed_stale_days": 4},
                "plaid_enabled": false}),
            "/rules" => json!([{"id": "r1", "type": "categorize", "state": "active", "priority": 1,
                "predicate": "payee contains \"Corner\"", "action": "-> expenses.food",
                "applied_count": 3, "last_applied_at": "2026-12-19T06:30:00Z"}]),
            "/prices/status" => {
                json!({"symbols": [{"symbol": "EXCO", "close": "62.24", "price_as_of": "2026-12-19",
                "source": "manual", "stale": false}]})
            }
            "/categorize/status" => json!({"configured": false}),
            "/connections"
            | "/connections/inventory"
            | "/tokens"
            | "/users"
            | "/prices/symbols" => json!([]),
            "/audit" => json!({"items": []}),
            "/clock" => json!({"ledger_today": "2026-12-24"}),
            _ => json!([]),
        };
        let body = if self.refused && route == "/config" {
            let refusal = json!({"code": "browser_sign_in_required",
                "message": "Use Purser's web app in a browser to approve this action."});
            Err(NetError::Status(403, refusal.to_string()))
        } else {
            Ok(value)
        };
        cx.defer(move |cx| on_body(body, cx));
        self.next.set(self.next.get() + 1);
        self.next.get()
    }
    fn unwatch(&self, _: u64) {}
    fn refresh(&self, _: &str, _: &mut gpui::App) {}
    fn is_live(&self) -> bool {
        false
    }
}

thread_local! {
    static SHELL: std::cell::RefCell<Option<gpui::Entity<shell::Shell>>> = const { std::cell::RefCell::new(None) };
}

fn open(cx: &mut TestAppContext, route: Route, admin: bool) -> &mut VisualTestContext {
    open_as(cx, route, admin, false)
}

fn open_as(
    cx: &mut TestAppContext,
    route: Route,
    admin: bool,
    refused: bool,
) -> &mut VisualTestContext {
    cx.update(|cx| {
        gpui_component::init(cx);
        let bindings = commands::key_bindings(cx);
        cx.bind_keys(bindings);
    });
    let config = Config {
        synthetic: true,
        synthetic_rows: 20,
        memory_secrets: true,
        watch_desktop: false,
        start: Some(StartPage::Route(route)),
        ..Config::default()
    };
    let (_, view) = cx.add_window_view(move |window, cx| {
        let shell = shell::build(config, window, cx);
        SHELL.with(|s| *s.borrow_mut() = Some(shell.clone()));
        Root::new(shell, window, cx)
    });
    view.run_until_parked();
    let source: Rc<dyn ReadSource> = Rc::new(Household {
        admin,
        refused,
        next: Cell::new(0),
    });
    view.update(|_, cx| reads::set_source(source, cx));
    view.run_until_parked();
    view
}

fn drawn(cx: &mut VisualTestContext, selector: &'static str) -> bool {
    cx.update(|window, cx| window.draw(cx).clear(cx));
    cx.debug_bounds(selector).is_some()
}

fn click(cx: &mut VisualTestContext, selector: &'static str) {
    cx.update(|window, cx| window.draw(cx).clear(cx));
    let target = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("missing control {selector}"));
    cx.simulate_click(target.center(), Modifiers::none());
    cx.run_until_parked();
}

fn route(cx: &mut VisualTestContext) -> Route {
    let shell = SHELL.with(|s| s.borrow().clone()).expect("shell built");
    cx.update(|_, cx| shell.read(cx).route(cx))
}

fn settings(section: &str) -> Route {
    Route::Settings {
        section: section.into(),
    }
}

#[gpui::test]
fn the_section_list_stays_beside_every_section(cx: &mut TestAppContext) {
    let view = open(cx, settings(""), true);
    // Settings itself is the overview: every section an administrator may open.
    assert!(drawn(view, "settings-item-connections"));
    assert!(drawn(view, "settings-item-general"));
    click(view, "settings-item-rules");
    assert_eq!(route(view), settings("rules"));
    // Beside Rules: the list, with Overview to go back to, and the rule's table.
    assert!(drawn(view, "settings-item-overview"));
    assert!(drawn(view, "settings-item-market-data"));
    assert!(drawn(view, "rules-row-0"));
    click(view, "settings-item-overview");
    assert_eq!(route(view), settings(""));
}

#[gpui::test]
fn a_member_sees_only_a_members_sections(cx: &mut TestAppContext) {
    let view = open(cx, settings(""), false);
    assert!(drawn(view, "settings-item-connections"));
    assert!(!drawn(view, "settings-item-general"));
    assert!(!drawn(view, "settings-item-users"));
    // Sent to an administrator's section, a member reads who manages it.
    view.update(|w, cx| shell::navigate(settings("users"), w, cx));
    view.run_until_parked();
    assert!(drawn(view, "settings-managed"));
}

#[gpui::test]
fn the_list_moves_with_the_keys_and_enter_opens(cx: &mut TestAppContext) {
    let view = open(cx, settings(""), false);
    // A member's list: Connections first; j moves onto it, Enter opens it.
    view.simulate_keystrokes("j enter");
    view.run_until_parked();
    assert_eq!(route(view), settings("connections"));
}

#[gpui::test]
fn a_settings_line_opens_its_sheet_with_enter_and_change(cx: &mut TestAppContext) {
    let view = open(cx, settings("general"), true);
    assert!(drawn(view, "line-timezone"));
    click(view, "attention-change");
    assert!(drawn(view, "general-sheet"));
    assert!(drawn(view, "attention-days"));
    click(view, "general-sheet-cancel");
    assert!(!drawn(view, "general-sheet"));
}

/// The person is signed in to the server (synthetic data stands for it here).
fn signed_in(cx: &mut VisualTestContext) -> bool {
    let shell = SHELL.with(|s| s.borrow().clone()).expect("shell built");
    cx.update(|_, cx| {
        !matches!(
            shell.read(cx).state().read(cx).session.connection,
            Connection::NotConnected(_)
        )
    })
}

/// Issue #99: the AI categorization tab on a device signed in without the role says what to do
/// and does it: the action asks first, Cancel changes nothing, and Sign out signs out.
#[gpui::test]
fn a_device_without_the_role_offers_to_sign_in_again(cx: &mut TestAppContext) {
    let view = open_as(cx, settings("categories/ai"), true, true);
    assert!(drawn(view, "ai-load"));
    assert!(
        !drawn(view, "ai-load-details"),
        "the server's text is not shown"
    );
    click(view, "ai-load-action");
    assert!(drawn(view, "sign-in-again"));
    click(view, "sign-in-again-cancel");
    assert!(!drawn(view, "sign-in-again"));
    assert!(signed_in(view));
    assert_eq!(route(view), settings("categories/ai"));

    // From the keyboard: the palette's command asks the same, starting on Cancel.
    view.update(|w, cx| w.dispatch_action(Box::new(commands::SignInAgain), cx));
    view.run_until_parked();
    assert!(drawn(view, "sign-in-again"));
    view.simulate_keystrokes("escape");
    view.run_until_parked();
    assert!(!drawn(view, "sign-in-again"));
    assert!(signed_in(view));

    click(view, "ai-load-action");
    click(view, "sign-in-again-ok");
    assert!(!drawn(view, "sign-in-again"));
    assert!(!signed_in(view), "the action reaches Sign out");
}

/// Every section whose settings come from the refused read says it, also those that used to
/// show dashes or nothing (Market data, Connections, Categories).
#[gpui::test]
fn every_section_of_the_refused_settings_says_it(cx: &mut TestAppContext) {
    let view = open_as(cx, settings("general"), true, true);
    assert!(drawn(view, "general-error-action"));
    for (section, action) in [
        ("categories", "load-config-action"),
        ("connections", "load-config-action"),
        ("market-data", "market-error-config-action"),
    ] {
        view.update(|w, cx| shell::navigate(settings(section), w, cx));
        view.run_until_parked();
        assert!(drawn(view, action), "{section}");
    }
}

/// A member keeps the words about who manages it, with no sign-in to offer.
#[gpui::test]
fn a_member_is_not_offered_to_sign_in_again(cx: &mut TestAppContext) {
    let view = open_as(cx, settings("categories/ai"), false, true);
    assert!(!drawn(view, "ai-load-action"));
}

/// Opened straight from the palette or as the app starts, a section is there before the server
/// says who the person is; its administrator's settings are read once it does.
#[gpui::test]
fn a_section_opened_directly_reads_its_settings(cx: &mut TestAppContext) {
    let view = open(cx, settings("categories/ai"), true);
    assert!(drawn(view, "line-ai-provider"));
}
