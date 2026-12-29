//! Settings (DESIGN.md §17.3 "Settings with a side navigation", L102): the section list stays
//! at the left, each section with its state, and the chosen section beside it at the reading
//! width. The sections, their groups and their words are the web's (`pages/settings/Layout.tsx`
//! and `Overview.tsx`).
//!
//! [`SettingsPage`] is every Settings route: it holds the section's own page (Connections,
//! Rules, Users, …, built by [`super::open_page`]) and draws the list beside it. A section page
//! draws its header with [`header`] and its tabs with [`tabs`], and says so in
//! `Page::draws_header`; for one that does not, the layout draws both above it. The list's
//! reads live in one [`Store`] that every Settings page shares while one is open, so moving
//! between sections reads nothing again.
//!
//! - An administrator on a device that signed in without the account's permissions reads that once,
//!   at the top, with the way to sign in again, and the administrators' sections are left out
//!   (L138).
//! - A person who is not an administrator sees only what a member may open; sent to an
//!   administrator's section (the palette), they read who manages it, and nothing of it is read.
//! - "Finish setting up" leads the list only while setup's steps are open.
//! - In a narrow page the list and the section take turns, as a desktop's split view collapses:
//!   Settings shows the list with what each section is for; a section shows alone, with
//!   "Settings" as its breadcrumb.
use super::{Page, PageHandle, ViewState, spending::shared::*};
use crate::{
    commands::{self, CommandId, OpenItem, SelectFirst, SelectLast, SelectNext, SelectPrev},
    kit::{
        self, controls,
        page_header::PageHeader,
        values::{self, plural},
    },
    nav::Route,
    overview::checklist,
    shell::{self, agent_panel::Anchor, state::AppState},
    ui::{self, PressExt as _},
};
use connections_state::{State, Tone};
use gpui::{
    AnyElement, App, Context, Entity, FocusHandle, Focusable, Global, Render, Role, WeakEntity,
    Window, div, prelude::*, rems,
};
use serde_json::Value;
use std::rc::Rc;

use super::connections::inventory as connections_state;

/// The groups the sections are listed in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    Finances,
    Agents,
    You,
    Admin,
}

impl Group {
    fn label(self) -> &'static str {
        match self {
            Group::Finances => "Your finances",
            Group::Agents => "Agents",
            Group::You => "You",
            Group::Admin => "Administration",
        }
    }
}

/// A tab of a section: its route's section and its name.
pub struct Tab {
    pub key: &'static str,
    pub label: &'static str,
    pub admin_only: bool,
}

/// A section of Settings.
pub struct Section {
    /// Its route's section (`Route::Settings { section }`).
    pub key: &'static str,
    pub label: &'static str,
    /// What it is for: the list's line and the section's subtitle.
    pub description: &'static str,
    pub group: Group,
    pub admin_only: bool,
    pub tabs: &'static [Tab],
}

const fn tab(key: &'static str, label: &'static str, admin_only: bool) -> Tab {
    Tab {
        key,
        label,
        admin_only,
    }
}

/// The sections in their order, as the web lists them.
pub const SECTIONS: &[Section] = &[
    Section {
        key: "connections",
        label: "Connections",
        description: "Your banks by provider, how often Purser checks them, and older history.",
        group: Group::Finances,
        admin_only: false,
        tabs: &[],
    },
    Section {
        key: "categories",
        label: "Categories",
        description: "Your category list and optional AI categorization.",
        group: Group::Finances,
        admin_only: false,
        tabs: &[
            tab("categories", "Categories", false),
            tab("categories/ai", "AI categorization", true),
        ],
    },
    Section {
        key: "rules",
        label: "Rules",
        description: "What Purser does on its own: link transfers, file and rename transactions.",
        group: Group::Finances,
        admin_only: false,
        tabs: &[
            tab("rules", "Categorize", false),
            tab("rules/rename", "Rename", false),
            tab("rules/transfers", "Transfers", false),
        ],
    },
    Section {
        key: "market-data",
        label: "Market data",
        description: "Where share prices come from, and how old a price may be before it counts \
                      as stale.",
        group: Group::Finances,
        admin_only: false,
        tabs: &[],
    },
    Section {
        key: "agents",
        label: "Agents & API",
        description: "Agent tools, API tokens, signed-in devices and events.",
        group: Group::Agents,
        admin_only: false,
        tabs: &[
            tab("agents", "Tokens", false),
            tab("agents/devices", "Signed-in devices", false),
            tab("agents/events", "Events", true),
            tab("agents/ask-before", "Ask me before", true),
            tab("agents/ui-integration", "UI integration", false),
        ],
    },
    Section {
        key: "security",
        label: "Your account",
        description: "Your own sign-in to Purser: change your password.",
        group: Group::You,
        admin_only: false,
        tabs: &[],
    },
    Section {
        key: "general",
        label: "General",
        description: "Time zone, automatic transfer linking, when a changed bill price alerts \
                      you, and what Needs attention counts.",
        group: Group::Admin,
        admin_only: true,
        tabs: &[],
    },
    Section {
        key: "users",
        label: "Users",
        description: "Who can sign in, and whether they are an administrator or a member.",
        group: Group::Admin,
        admin_only: true,
        tabs: &[],
    },
    Section {
        key: "security/server",
        label: "Security",
        description: "Single sign-on, how long a sign-in lasts, and the encryption key.",
        group: Group::Admin,
        admin_only: true,
        tabs: &[],
    },
    Section {
        key: "audit",
        label: "Audit log",
        description: "Every change, the person or agent who made it, and when.",
        group: Group::Admin,
        admin_only: true,
        tabs: &[],
    },
];

/// Setup's steps, as the list's first item while any is open.
pub const SETUP: Section = Section {
    key: "setup",
    label: "Finish setting up",
    description: "Record the encryption key, connect a bank feed and an agent.",
    group: Group::Admin,
    admin_only: true,
    tabs: &[],
};

/// The overview's subtitle.
pub const SUBTITLE: &str = "How Purser gets your data, who and what can reach it, and how it runs.";

/// The section a route's section belongs to (a tab's section, an audit filter's Audit log).
pub fn section_of(section: &str) -> Option<&'static Section> {
    if section == SETUP.key {
        return Some(&SETUP);
    }
    if section.starts_with("audit/") {
        return SECTIONS.iter().find(|s| s.key == "audit");
    }
    SECTIONS
        .iter()
        .find(|s| s.key == section || s.tabs.iter().any(|t| t.key == section))
}

/// The tab a route's section names, if its section has tabs.
fn tab_of(section: &str) -> Option<&'static Tab> {
    section_of(section)?.tabs.iter().find(|t| t.key == section)
}

/// Whether `section` is closed to a member (an administrator's section or tab).
pub fn admin_only(section: &str) -> bool {
    section_of(section).is_some_and(|s| s.admin_only)
        || tab_of(section).is_some_and(|t| t.admin_only)
}

/// What the top of Settings says on a device whose sign-in may not use the person's role.
pub const WITHOUT_ROLE: &str = "This device signed in without your account's permissions, so the \
     administrators' settings are left out. Sign in again on this device and choose Allow.";

/// What stands in place of an administrator's section on such a device, under [`WITHOUT_ROLE`].
pub fn without_role_words(label: &str) -> String {
    format!("{label} needs your account's permissions on this device.")
}

/// What a member reads in place of an administrator's section or tab.
pub fn managed_words(label: &str) -> String {
    format!("{label} is managed by an administrator. Ask an admin of this Purser to change it.")
}

// ---------------------------------------------------------------------------------------------
// The sections' states
// ---------------------------------------------------------------------------------------------

fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

/// A section's line in the list: its state (and for Connections, a detail in place of what it
/// is for), from the reads the web's overview makes. `None` until its read answers.
pub fn section_state(
    key: &str,
    data: &Data,
    setup: Option<&checklist::Setup>,
    now: i64,
) -> (Option<String>, Option<State>) {
    let quiet = |t: String| Some(State::new(t, Tone::Quiet));
    match key {
        "setup" => {
            let open = setup.map_or(0, |s| s.items.iter().filter(|i| !i.done).count());
            (
                None,
                (open > 0).then(|| State::new(format!("{open} to do"), Tone::Warn)),
            )
        }
        "connections" => connections_state::overview(
            data.get("connections"),
            data.get("inventory"),
            data.get("config"),
            now,
        ),
        "categories" => (
            None,
            data.get("ai")["configured"]
                .as_bool()
                .and_then(|on| quiet(if on { "AI on" } else { "AI off" }.into())),
        ),
        "rules" => {
            let Some(rules) = data.get("rules").as_array() else {
                return (None, None);
            };
            let count = |state: &str| rules.iter().filter(|r| r["state"] == state).count() as i64;
            let mut text = plural(count("active"), "rule", "rules");
            if count("draft") > 0 {
                text.push_str(&format!(
                    " · {} to review",
                    plural(count("draft"), "draft", "drafts")
                ));
            }
            (None, quiet(text))
        }
        "market-data" => {
            let Some(symbols) = data.get("prices")["symbols"].as_array() else {
                return (None, None);
            };
            let n = symbols.len() as i64;
            let stale = symbols.iter().filter(|s| s["stale"] == true).count();
            (
                None,
                Some(if n == 0 {
                    State::new("No symbols to price", Tone::Quiet)
                } else if stale > 0 {
                    State::new(
                        format!("{stale} of {} stale", plural(n, "price", "prices")),
                        Tone::Warn,
                    )
                } else {
                    State::new(
                        format!("{}, prices current", plural(n, "symbol", "symbols")),
                        Tone::Ok,
                    )
                }),
            )
        }
        "agents" => {
            let Some(tokens) = data.get("tokens").as_array() else {
                return (None, None);
            };
            let api: Vec<&Value> = tokens.iter().filter(|t| t["kind"] == "api").collect();
            if api.is_empty() {
                return (None, quiet("No tokens yet".into()));
            }
            let used = api
                .iter()
                .filter_map(|t| crate::accounts::parse_timestamp(txt(t, "last_used_at")))
                .max();
            let used = match used {
                Some(at) => format!("last used {}", values::relative_time(at, now)),
                None => "never used".into(),
            };
            (
                None,
                quiet(format!(
                    "{} · {used}",
                    plural(api.len() as i64, "token", "tokens")
                )),
            )
        }
        "general" => (
            None,
            data.get("config")["values"]["timezone"]
                .as_str()
                .and_then(|tz| quiet(tz.into())),
        ),
        "users" => (
            None,
            data.get("users").as_array().and_then(|u| {
                let disabled = u.iter().filter(|u| u["disabled_at"].is_string()).count();
                let mut words = plural(u.len() as i64, "user", "users");
                if disabled > 0 {
                    words.push_str(&format!(" · {disabled} disabled"));
                }
                quiet(words)
            }),
        ),
        "security/server" => {
            let v = &data.get("config")["values"];
            let Some(days) = v["session_ttl_days"].as_u64() else {
                return (None, None);
            };
            let how = if v["oidc_enabled"] == true {
                "Password and single sign-on"
            } else {
                "Password sign-in"
            };
            (None, quiet(format!("{how} · {days}-day sessions")))
        }
        "audit" => {
            if !data.answered("audit") || data.error("audit").is_some() {
                return (None, None);
            }
            let at = crate::accounts::parse_timestamp(txt(&data.get("audit")["items"][0], "at"));
            (
                None,
                quiet(match at {
                    Some(at) => format!("Last change {}", values::relative_time(at, now)),
                    None => "No changes yet".into(),
                }),
            )
        }
        _ => (None, None),
    }
}

// ---------------------------------------------------------------------------------------------
// The shared reads
// ---------------------------------------------------------------------------------------------

/// What the list shows, read once for every Settings page open at a time.
pub struct Store {
    state: Entity<AppState>,
    data: Data,
    setup: Option<checklist::Setup>,
    setup_epoch: u64,
    /// The list's keyboard focus and the item it is on.
    focus: FocusHandle,
    cursor: usize,
}

struct Slot(WeakEntity<Store>);
impl Global for Slot {}

impl Report for Store {
    fn reads(&mut self) -> &mut Data {
        &mut self.data
    }
    fn changed(&mut self, key: &str, cx: &mut Context<Self>) {
        if key == "me" && self.admin() && !self.data.answered("config") {
            // The administrators' reads, never made for a member (the web's `adminOnly`).
            self.data.watch("config", "/config", cx);
            self.data.watch("users", "/users", cx);
            self.data.watch("audit", "/audit?kind=change&limit=1", cx);
            self.load_setup(cx);
        }
    }
}

impl Store {
    /// The store every open Settings page shares; made when the first opens, dropped (its reads
    /// with it) when the last closes.
    pub fn get(state: &Entity<AppState>, cx: &mut App) -> Entity<Store> {
        if let Some(store) = cx.try_global::<Slot>().and_then(|s| s.0.upgrade()) {
            return store;
        }
        let store = cx.new(|cx| {
            let mut store = Store {
                state: state.clone(),
                data: Data::default(),
                setup: None,
                setup_epoch: 0,
                focus: cx.focus_handle().tab_stop(true),
                cursor: 0,
            };
            on_session_change(state, cx, |s: &mut Store| {
                s.data.clear();
                s.setup = None;
            });
            cx.observe_global::<crate::reads::Reads>(|s, cx| s.watch(cx))
                .detach();
            store.watch(cx);
            store
        });
        cx.set_global(Slot(store.downgrade()));
        store
    }

    fn watch(&mut self, cx: &mut Context<Self>) {
        self.data.clear();
        self.data.watch("me", "/auth/me", cx);
        self.data.watch("connections", "/connections", cx);
        self.data.watch("inventory", "/connections/inventory", cx);
        self.data.watch("ai", "/categorize/status", cx);
        self.data.watch("rules", "/rules", cx);
        self.data.watch("prices", "/prices/status", cx);
        self.data
            .watch("tokens", "/tokens?include_expired=false", cx);
    }

    fn load_setup(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.state.read(cx).api.clone() else {
            return;
        };
        self.setup_epoch += 1;
        let epoch = self.setup_epoch;
        let rx = crate::net::spawn(async move { checklist::load(&api).await });
        cx.spawn(async move |weak, cx| {
            let setup = rx.recv().await.ok().flatten();
            weak.update(cx, |s, cx| {
                if s.setup_epoch == epoch {
                    s.setup = setup;
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// Whether the person may administer from this device; false until `/auth/me` answers.
    pub fn admin(&self) -> bool {
        self.admin_role() && !self.without_role()
    }

    fn admin_role(&self) -> bool {
        list(&self.data.get("me")["scopes"])
            .iter()
            .any(|s| s == "admin")
    }

    /// Whether an administrator's sign-in on this device may not use the role, as the server
    /// says up front (`role_access`, purser#1579). A server that does not send it (2026.12.9)
    /// refuses each read instead, and the section it was for says so (L113).
    fn without_role(&self) -> bool {
        self.admin_role() && self.data.get("me")["role_access"] == false
    }

    /// Whether `/auth/me` has answered with who the person is (a failed read says nothing).
    fn known(&self) -> bool {
        !self.data.get("me").is_null()
    }

    /// The sections this person may open, in order: setup first while it has steps open (or
    /// is the section shown), then each group's.
    fn visible(&self, current: &str) -> Vec<&'static Section> {
        let admin = self.admin();
        let setup_open = self.setup.as_ref().is_some_and(|s| s.checklist_open());
        let mut out = Vec::new();
        if admin && (setup_open || current == SETUP.key) {
            out.push(&SETUP);
        }
        out.extend(SECTIONS.iter().filter(|s| admin || !s.admin_only));
        out
    }

    fn state_of(&self, key: &str) -> (Option<String>, Option<State>) {
        section_state(key, &self.data, self.setup.as_ref(), now())
    }
}

/// Whether the signed-in person is an administrator, as the open Settings page read it.
pub fn is_admin(cx: &App) -> bool {
    cx.try_global::<Slot>()
        .and_then(|s| s.0.upgrade())
        .is_some_and(|s| s.read(cx).admin())
}

// ---------------------------------------------------------------------------------------------
// What a section draws: its header and tabs
// ---------------------------------------------------------------------------------------------

/// Hand the page to `f` each time the Settings page hears something while the person is an
/// administrator, so also when `/auth/me` answers after the page opened (straight from the
/// palette, or after a reconnect). `f` starts the administrator's reads it does not have yet.
pub fn on_admin<T: 'static>(cx: &mut Context<T>, f: impl Fn(&mut T, &mut Context<T>) + 'static) {
    let Some(store) = cx.try_global::<Slot>().and_then(|s| s.0.upgrade()) else {
        return;
    };
    cx.observe(&store, move |page, store, cx| {
        if store.read(cx).admin() {
            f(page, cx);
        }
    })
    .detach();
}

thread_local! {
    /// The Settings page's width as last drawn (the window less the sidebar and a docked agent
    /// panel), for [`collapsed`].
    static PAGE_WIDTH: std::cell::Cell<Option<gpui::Pixels>> = const { std::cell::Cell::new(None) };
}

/// The narrowest page that keeps the list beside a section: the list's 15 rem and a section of
/// about 31 rem.
const SPLIT_FROM: f32 = 46.;

/// Whether the page is too narrow for the list beside the section: the two take turns. It reads
/// the width the page last had, else the window less the sidebar.
pub fn collapsed(window: &Window) -> bool {
    page_rems(window) < SPLIT_FROM
}

/// How many rem wide a section is: the page, less the list while it is beside it.
pub fn section_rems(window: &Window) -> f32 {
    page_rems(window) - if collapsed(window) { 0. } else { 15. }
}

fn page_rems(window: &Window) -> f32 {
    let rem = window.rem_size();
    let page = PAGE_WIDTH.with(|w| w.get()).unwrap_or_else(|| {
        let width = shell::sidebar::window_width(window);
        width - shell::sidebar::width_for(rems(width / rem)).to_pixels(rem)
    });
    page / rem
}

/// A section's header: Back and Forward, its name and what it is for; "Settings" as its
/// breadcrumb while the list is not beside it. Add the section's main action with `.action`.
pub fn header(section: &str, window: &Window) -> PageHeader {
    let (title, description) = match section_of(section) {
        Some(s) => (s.label, s.description),
        None => ("Settings", SUBTITLE),
    };
    // The description wraps in a narrow page instead of running out of the header.
    let header = PageHeader::new(title).fact_el(div().flex_1().min_w_0().child(description));
    if collapsed(window) && !section.is_empty() {
        header.crumb("Settings", home())
    } else {
        header
    }
}

/// A section's tabs (Categories, Rules, Agents & API), each its own route, as the web's are
/// its own addresses; a member sees no administrator's tab. `counts` follow a tab's name
/// (Rules' live rules). `None` for a section without tabs.
pub fn tabs(section: &str, counts: &[(&str, usize)], cx: &App) -> Option<AnyElement> {
    let s = section_of(section)?;
    if s.tabs.is_empty() {
        return None;
    }
    let admin = is_admin(cx);
    let visible: Vec<&Tab> = s.tabs.iter().filter(|t| admin || !t.admin_only).collect();
    let labels: Vec<String> = visible
        .iter()
        .map(|t| match counts.iter().find(|(k, _)| *k == t.key) {
            Some((_, n)) => format!("{} {n}", t.label),
            None => t.label.to_string(),
        })
        .collect();
    let options: Vec<(usize, &str)> = labels.iter().map(String::as_str).enumerate().collect();
    let chosen = visible.iter().position(|t| t.key == section).unwrap_or(0);
    let keys: Vec<&'static str> = visible.iter().map(|t| t.key).collect();
    Some(
        div()
            .flex_shrink_0()
            .child(controls::tabs(
                "settings-tabs",
                &options,
                chosen,
                Rc::new(move |ix: usize, w: &mut Window, cx: &mut App| {
                    shell::navigate(
                        Route::Settings {
                            section: keys[ix].into(),
                        },
                        w,
                        cx,
                    )
                }),
            ))
            .into_any_element(),
    )
}

fn home() -> Route {
    Route::Settings {
        section: String::new(),
    }
}

// ---------------------------------------------------------------------------------------------
// The page
// ---------------------------------------------------------------------------------------------

/// Every Settings route: the list and the chosen section.
pub struct SettingsPage {
    section: String,
    store: Entity<Store>,
    /// The page's own focus, where the keys go while no section page is shown.
    focus: FocusHandle,
    /// The section's own page; `None` on Settings itself (the overview).
    child: Option<Box<dyn PageHandle>>,
}

impl SettingsPage {
    pub fn new(
        state: Entity<AppState>,
        section: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let store = Store::get(&state, cx);
        // Once the person is known not to be an administrator, an administrator's section is
        // not drawn: the keys stay on the page rather than on a page that is gone.
        cx.observe_in(&store, window, |p: &mut Self, _, window, cx| {
            let lost = p
                .child
                .as_ref()
                .is_some_and(|c| c.focus_handle(cx).contains_focused(window, cx));
            if lost && p.blocked(cx) {
                window.focus(&p.focus, cx);
            }
            cx.notify();
        })
        .detach();
        let known = section_of(&section).is_some();
        let section = if known { section } else { String::new() };
        // A member's administrator section opens nothing (no read of it is made).
        let member = store.read(cx).known() && !store.read(cx).admin();
        let child = (!section.is_empty() && !(member && admin_only(&section))).then(|| {
            super::open_page(
                &Route::Settings {
                    section: section.clone(),
                },
                &state,
                window,
                cx,
            )
        });
        let page = SettingsPage {
            section,
            store,
            focus: cx.focus_handle(),
            child,
        };
        page.point_at_current(cx);
        page
    }

    /// Put the list's keyboard cursor on the section shown.
    fn point_at_current(&self, cx: &mut Context<Self>) {
        let current = section_of(&self.section).map_or("", |s| s.key);
        let at = self
            .entries(cx)
            .iter()
            .position(|e| e.key == current)
            .unwrap_or(0);
        self.store.update(cx, |s, _| s.cursor = at);
    }

    /// The list's items: Overview (beside a section), then the visible sections.
    fn entries(&self, cx: &App) -> Vec<Entry> {
        let store = self.store.read(cx);
        let mut out = vec![Entry {
            key: "",
            label: "Overview",
            description: SUBTITLE,
            group: None,
        }];
        for s in store.visible(&self.section) {
            out.push(Entry {
                key: s.key,
                label: s.label,
                description: s.description,
                group: (s.key != SETUP.key).then_some(s.group),
            });
        }
        out
    }

    fn open_entry(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let entries = self.entries(cx);
        let Some(e) = entries.get(ix) else { return };
        self.store.update(cx, |s, _| s.cursor = ix);
        if section_of(&self.section).map_or("", |s| s.key) == e.key {
            return;
        }
        shell::navigate(
            Route::Settings {
                section: e.key.into(),
            },
            window,
            cx,
        );
    }

    fn move_cursor(&mut self, to: impl Fn(usize, usize) -> usize, cx: &mut Context<Self>) {
        let len = self.entries(cx).len();
        // The overview leaves Overview out of its own list.
        self.store.update(cx, |s, cx| {
            s.cursor = to(s.cursor, len).min(len.saturating_sub(1));
            cx.notify();
        });
    }

    /// The list. `detailed`: the overview's form, each section with what it is for, grouped
    /// under headings in framed lists; else the column beside a section.
    fn list(&self, detailed: bool, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let t = crate::appearance::tokens(cx);
        let store = self.store.read(cx);
        let focused = store.focus.is_focused(window);
        let cursor = store.cursor;
        let current = section_of(&self.section).map_or("", |s| s.key);
        let entries = self.entries(cx);
        let n = entries.len();
        let admin = store.admin();
        let states: Vec<_> = entries
            .iter()
            .map(|e| {
                if e.key.is_empty() {
                    (None, None)
                } else {
                    store.state_of(e.key)
                }
            })
            .collect();
        let focus = store.focus.clone();
        let mut column =
            div()
                .id(if detailed {
                    "settings-overview"
                } else {
                    "settings-list"
                })
                .role(Role::ListBox)
                .aria_label("Settings sections")
                .track_focus(&focus)
                .key_context(commands::LIST)
                .on_action(cx.listener(|p, _: &SelectNext, _, cx| p.move_cursor(|c, _| c + 1, cx)))
                .on_action(cx.listener(|p, _: &SelectPrev, _, cx| {
                    p.move_cursor(|c, _| c.saturating_sub(1), cx)
                }))
                .on_action(cx.listener(|p, _: &SelectFirst, _, cx| p.move_cursor(|_, _| 0, cx)))
                .on_action(cx.listener(|p, _: &SelectLast, _, cx| p.move_cursor(|_, len| len, cx)))
                .on_action(cx.listener(|p, _: &OpenItem, w, cx| {
                    let at = p.store.read(cx).cursor;
                    p.open_entry(at, w, cx)
                }))
                .flex()
                .flex_col()
                .gap_1();
        let mut group: Option<Group> = None;
        // The overview's rows of the group being drawn, framed together when it ends.
        let mut framed: Vec<AnyElement> = Vec::new();
        let frame = |rows: Vec<AnyElement>| {
            div()
                .flex()
                .flex_col()
                .rounded_lg()
                .border_1()
                .border_color(crate::appearance::hsla(t.border))
                .bg(crate::appearance::hsla(t.raised))
                .overflow_hidden()
                .children(rows)
        };
        for (ix, e) in entries.iter().enumerate() {
            if detailed && ix == 0 {
                continue;
            }
            if e.group != group && e.group.is_some() {
                group = e.group;
                let g = e.group.unwrap_or(Group::Finances);
                if !framed.is_empty() {
                    column = column.child(frame(std::mem::take(&mut framed)));
                }
                let heading = div()
                    .flex()
                    .flex_wrap()
                    .items_baseline()
                    .gap_2()
                    .mt(rems(if detailed { 1.0 } else { 0.75 }))
                    .px(rems(if detailed { 0.0 } else { 0.625 }))
                    .child(if detailed {
                        ui::heading(format!("settings-group-{ix}"), 2, g.label())
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                    } else {
                        ui::heading(format!("settings-group-{ix}"), 2, g.label().to_uppercase())
                            .text_xs()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(crate::appearance::hsla(t.text_secondary))
                    })
                    .when(detailed && g == Group::Admin && admin, |d| {
                        d.child(
                            div()
                                .text_sm()
                                .text_color(crate::appearance::hsla(t.text_secondary))
                                .child("Only administrators see these."),
                        )
                    });
                column = column.child(heading);
            }
            let (detail, state) = states[ix].clone();
            let item = self.item(
                ix,
                n,
                e,
                detail,
                state,
                detailed,
                e.key == current,
                focused && cursor == ix,
                cx,
            );
            if detailed && e.group.is_some() {
                let first = framed.is_empty();
                framed.push(
                    div()
                        .when(!first, |d| {
                            d.border_t_1()
                                .border_color(crate::appearance::hsla(t.border))
                        })
                        .child(item)
                        .into_any_element(),
                );
            } else {
                column = column.child(item);
            }
        }
        if !framed.is_empty() {
            column = column.child(frame(framed));
        }
        column.into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn item(
        &self,
        ix: usize,
        n: usize,
        e: &Entry,
        detail: Option<String>,
        state: Option<State>,
        detailed: bool,
        current: bool,
        cursor: bool,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let t = crate::appearance::tokens(cx);
        let secondary = crate::appearance::hsla(t.text_secondary);
        let state_el = state.as_ref().map(|s| {
            let colour = match s.tone {
                Tone::Ok => t.positive,
                Tone::Warn => t.warning,
                Tone::Bad => t.negative,
                Tone::Quiet => t.text_secondary,
            };
            div()
                .flex()
                .items_center()
                .gap_1p5()
                .min_w_0()
                .text_color(crate::appearance::hsla(colour))
                .when(s.tone != Tone::Quiet, |d| {
                    d.font_weight(gpui::FontWeight::MEDIUM).child(
                        div()
                            .flex_shrink_0()
                            .size(rems(0.5))
                            .rounded_full()
                            .bg(crate::appearance::hsla(colour)),
                    )
                })
                .child(div().min_w_0().truncate().child(s.text.clone()))
        });
        let spoken = match &state {
            Some(s) => format!("{}, {}", e.label, s.text),
            None => e.label.to_string(),
        };
        let key = e.key;
        let row = div()
            .id(gpui::ElementId::Name(
                format!(
                    "settings-item-{}",
                    if key.is_empty() { "overview" } else { key }
                )
                .into(),
            ))
            .debug_selector(move || {
                format!(
                    "settings-item-{}",
                    if key.is_empty() { "overview" } else { key }
                )
            })
            .role(Role::ListBoxOption)
            .aria_label(spoken)
            .aria_position_in_set(ix + 1)
            .aria_size_of_set(n)
            .aria_selected(current)
            .cursor_pointer()
            .border_1()
            .border_color(ui::focus_border(cursor, cx))
            .hover(move |s| s.bg(crate::appearance::hsla(t.selected_row)))
            .on_press(ui::pressed(cx, move |p, w, cx| p.open_entry(ix, w, cx)));
        if detailed {
            row.flex()
                .flex_wrap()
                .items_center()
                .gap_x_4()
                .gap_y_1()
                .px_4()
                .py_3()
                .child(
                    div()
                        .flex_1()
                        .min_w(rems(14.))
                        .flex()
                        .flex_col()
                        .child(div().font_weight(gpui::FontWeight::SEMIBOLD).child(e.label))
                        .child(
                            div()
                                .text_sm()
                                .text_color(secondary)
                                .child(detail.unwrap_or_else(|| e.description.to_string())),
                        ),
                )
                .children(state_el.map(|s| s.text_sm()))
                .child(div().text_color(secondary).child("›"))
        } else {
            row.flex()
                .flex_col()
                .px(rems(0.625))
                .py(rems(0.3))
                .rounded_md()
                .when(current, |d| {
                    d.bg(crate::appearance::hsla(t.selected_row))
                        .text_color(crate::appearance::hsla(t.accent))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                })
                .child(div().truncate().child(e.label))
                .children(state_el.map(|s| s.text_xs().font_weight(gpui::FontWeight::NORMAL)))
        }
    }

    fn body(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let store = self.store.read(cx);
        let member = store.known() && !store.admin();
        let without_role = store.without_role();
        let label = tab_of(&self.section)
            .map(|t| t.label)
            .or(section_of(&self.section).map(|s| s.label))
            .unwrap_or("Settings");
        let blocked = member && admin_only(&self.section);
        let draws = self.child.as_ref().is_some_and(|c| c.draws_header(cx));
        let mut col = div()
            .id("settings-section")
            .track_focus(&self.focus)
            .size_full()
            .min_w_0()
            .flex()
            .flex_col();
        if !draws || blocked {
            col = col.child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .px_4()
                    .pt_4()
                    .child(header(&self.section, window))
                    .children(tabs(&self.section, &[], cx)),
            );
        }
        if blocked {
            return col
                .child(
                    div()
                        .p_4()
                        .child(kit::layout::reading().child(kit::notice::Notice::info(
                            "settings-managed",
                            if without_role {
                                without_role_words(label)
                            } else {
                                managed_words(label)
                            },
                        ))),
                )
                .into_any_element();
        }
        match &self.child {
            Some(child) => col.child(div().flex_1().min_h_0().child(child.view())),
            None => col,
        }
        .into_any_element()
    }
}

/// One item of the list.
struct Entry {
    key: &'static str,
    label: &'static str,
    description: &'static str,
    /// `None` for Overview and setup, which sit above the groups.
    group: Option<Group>,
}

impl SettingsPage {
    /// Whether the section is an administrator's and the person is known not to be one.
    fn blocked(&self, cx: &App) -> bool {
        let store = self.store.read(cx);
        store.known() && !store.admin() && admin_only(&self.section)
    }
}

impl Focusable for SettingsPage {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        match &self.child {
            Some(child) if !self.blocked(cx) => child.focus_handle(cx),
            // The overview's list, or the page itself (a member's notice).
            _ if self.section.is_empty() => self.store.read(cx).focus.clone(),
            _ => self.focus.clone(),
        }
    }
}

impl Page for SettingsPage {
    fn route(&self) -> Route {
        Route::Settings {
            section: self.section.clone(),
        }
    }
    fn draws_header(&self) -> bool {
        true
    }
    fn save_view(&self, window: &Window, cx: &App) -> Option<ViewState> {
        self.child.as_ref()?.save_view(window, cx)
    }
    fn restore_view(&mut self, view: ViewState, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(child) = &self.child {
            child.restore_view(view, window, cx);
        }
    }
    fn commands(&self) -> &'static [CommandId] {
        &[]
    }
    fn hints(&self) -> &'static [CommandId] {
        &[CommandId::SelectNext, CommandId::OpenItem]
    }
    fn run_command(&mut self, id: CommandId, window: &mut Window, cx: &mut Context<Self>) -> bool {
        match &self.child {
            Some(child) => child.run_command(id, window, cx),
            None => false,
        }
    }
    fn anchor(&self, window: &Window, cx: &App) -> Option<Anchor> {
        match &self.child {
            Some(child) => child.anchor(window, cx),
            None => Some(Anchor::page(&self.route())),
        }
    }
    fn anchors(&self, window: &Window, cx: &App) -> Vec<Anchor> {
        match &self.child {
            Some(child) => child.anchors(window, cx),
            None => self.anchor(window, cx).into_iter().collect(),
        }
    }
    fn reveal(
        &mut self,
        kind: &str,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.child
            .as_ref()
            .is_some_and(|c| c.reveal(kind, id, window, cx))
    }
    fn entities_changed(
        &mut self,
        entities: &[(String, String)],
        agent: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(child) = &self.child {
            child.entities_changed(entities, agent, window, cx);
        }
    }
}

impl Render for SettingsPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let narrow = collapsed(window);
        // Said once, over the list and the section alike.
        let without_role = self.store.read(cx).without_role().then(|| {
            div().flex_shrink_0().px_4().pt_4().child(
                kit::notice::Notice::warning("settings-without-role", WITHOUT_ROLE)
                    .action("Sign in again…", shell::sign_in_again),
            )
        });
        let page = div()
            .size_full()
            .min_w_0()
            .flex()
            .flex_col()
            .children(without_role);
        let root = div()
            .id("settings")
            .role(Role::Main)
            .aria_label("Settings")
            .relative()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .flex()
            // Measure the page as drawn: when its width crosses the split, draw again.
            .child(
                gpui::canvas(
                    move |bounds, window, _| {
                        let before = PAGE_WIDTH.with(|w| w.replace(Some(bounds.size.width)));
                        let rem = window.rem_size();
                        let crossed = before.is_none_or(|b| {
                            (b / rem < SPLIT_FROM) != (bounds.size.width / rem < SPLIT_FROM)
                        });
                        if crossed {
                            window.refresh();
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            );
        if self.child.is_none() && self.section.is_empty() {
            // The overview: the list with what each section is for; beside the column of
            // sections in a wide page.
            let overview = div()
                .id("settings-scroll")
                .flex_1()
                .min_w_0()
                .overflow_y_scroll()
                .p_4()
                .flex()
                .flex_col()
                .gap_3()
                .child(header("", window))
                .child(kit::layout::reading().child(self.list(true, window, cx)));
            return page.child(root.child(overview));
        }
        let column = (!narrow).then(|| {
            let t = crate::appearance::tokens(cx);
            div()
                .id("settings-sections")
                .flex_shrink_0()
                .w(rems(15.))
                .h_full()
                .overflow_y_scroll()
                .border_r_1()
                .border_color(crate::appearance::hsla(t.border))
                .px_2()
                .py_4()
                .child(
                    div()
                        .px(rems(0.625))
                        .pb_1()
                        .text_lg()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .child("Settings"),
                )
                .child(self.list(false, window, cx))
        });
        page.child(root.children(column).child(self.body(window, cx)))
    }
}

// ---------------------------------------------------------------------------------------------
// The parts a section is built from
// ---------------------------------------------------------------------------------------------

/// One setting in a section's list of settings (DESIGN.md §17.3, L104): its name, what it is
/// for, its value in words, and "Change…", which opens the side sheet. The web's card with its
/// own fields and Save becomes this line; the fields are in the sheet.
pub struct Line {
    /// Names the line's elements (`{id}-change`) and its row in walkthroughs.
    pub id: &'static str,
    pub title: gpui::SharedString,
    pub help: Option<gpui::SharedString>,
    /// The value in words (`kit::values`).
    pub value: AnyElement,
    /// A result to show under the line ("Saved.").
    pub notice: Option<AnyElement>,
    /// Whether the person may change it (false: the line only shows the value).
    pub editable: bool,
}

/// A section's settings as a list: j/k and the arrows move between them, Enter or `e` opens the
/// focused one's sheet, as its Change… button does. The page adds the list keys (`SelectNext`,
/// `OpenItem`, `EditItem`) on the element this returns.
#[allow(clippy::too_many_arguments)]
pub fn lines(
    id: &'static str,
    label: &str,
    lines: Vec<Line>,
    focused: Option<usize>,
    focus: &FocusHandle,
    on_change: OnIndex,
    on_focus: OnIndex,
    window: &Window,
    cx: &App,
) -> gpui::Stateful<gpui::Div> {
    let t = crate::appearance::tokens(cx);
    let has_focus = focus.contains_focused(window, cx);
    let n = lines.len();
    let mut list = div()
        .id(id)
        .role(Role::List)
        .aria_label(label.to_string())
        .track_focus(focus)
        .key_context(commands::LIST)
        .flex()
        .flex_col()
        .rounded_lg()
        .border_1()
        .border_color(crate::appearance::hsla(t.border))
        .bg(crate::appearance::hsla(t.raised));
    for (ix, line) in lines.into_iter().enumerate() {
        let current = focused == Some(ix);
        let change = on_change.clone();
        let select = on_focus.clone();
        let spoken = format!("{}", line.title);
        let row_id = line.id;
        let row = div()
            .id(gpui::ElementId::Name(format!("{id}-{row_id}").into()))
            .debug_selector(move || format!("line-{row_id}"))
            .role(Role::ListItem)
            .aria_label(spoken)
            .aria_position_in_set(ix + 1)
            .aria_size_of_set(n)
            .aria_selected(current)
            .when(ix > 0, |d| {
                d.border_t_1()
                    .border_color(crate::appearance::hsla(t.border))
            })
            .when(current && has_focus, |d| {
                d.bg(crate::appearance::hsla(t.selected_row))
            })
            .px_4()
            .py_3()
            .flex()
            .flex_col()
            .gap_2()
            .on_press(move |w, cx| select(ix, w, cx))
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap_3()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .child(line.title.clone()),
                            )
                            .children(line.help.map(|h| {
                                div()
                                    .text_sm()
                                    .text_color(crate::appearance::hsla(t.text_secondary))
                                    .child(h)
                            }))
                            .child(div().pt_1().child(line.value)),
                    )
                    .when(line.editable, |d| {
                        d.child(
                            controls::button(
                                format!("{row_id}-change"),
                                "Change…",
                                controls::Kind::Standard,
                            )
                            .accessibility_label(format!("Change {}", line.title))
                            .on_press(move |w, cx| change(ix, w, cx)),
                        )
                    }),
            )
            .children(line.notice);
        list = list.child(row);
    }
    list
}

/// What a value reads while its read has not answered, or failed.
pub fn not_loaded() -> &'static str {
    values::MISSING
}

/// What pressing a line or a row does, given its index.
pub type OnIndex = Rc<dyn Fn(usize, &mut Window, &mut App)>;

/// A handler that takes an index (a line, a row) and runs `f` on the view `cx` belongs to.
pub fn with_ix<T: 'static>(
    cx: &Context<T>,
    f: impl Fn(&mut T, usize, &mut Window, &mut Context<T>) + 'static,
) -> OnIndex {
    let this = cx.entity().downgrade();
    Rc::new(move |ix, window, cx| {
        this.update(cx, |this, cx| f(this, ix, window, cx)).ok();
    })
}

/// Send one request to the server for a section and hand its answer to `done` on the view, in
/// its window (so it can give the focus back). Without a sign-in, `done` hears why.
pub fn send<T: 'static>(
    state: &Entity<AppState>,
    method: reqwest::Method,
    path: impl Into<String>,
    body: Option<Value>,
    window: &mut Window,
    cx: &mut Context<T>,
    done: impl FnOnce(&mut T, Result<Value, crate::net::NetError>, &mut Window, &mut Context<T>)
    + 'static,
) {
    let path = path.into();
    let Some(api) = state.read(cx).api.clone() else {
        let e = crate::net::NetError::Other("Sign in again.".into());
        cx.defer_in(window, move |this, window, cx| {
            done(this, Err(e), window, cx)
        });
        return;
    };
    let state = state.clone();
    let rx = crate::net::spawn(async move { api.send_json(method, &path, body.as_ref()).await });
    cx.spawn_in(window, async move |weak, cx| {
        let answer = rx
            .recv()
            .await
            .unwrap_or_else(|e| Err(crate::net::NetError::Other(e.to_string())));
        weak.update_in(cx, |this, window, cx| {
            if let Err(e) = &answer {
                state.update(cx, |s, cx| s.request_failed(e, cx));
            }
            done(this, answer, window, cx);
            cx.notify();
        })
        .ok();
    })
    .detach();
}

/// A timestamp the server sent, on the clock: "Today 9:42 PM", "Dec 19, 6:30 AM"; "—" without.
pub fn when(ts: &str) -> String {
    match crate::accounts::parse_timestamp(ts) {
        Some(at) => {
            values::local_time(at, now()).unwrap_or_else(|| values::relative_time(at, now()))
        }
        None if ts.is_empty() => values::MISSING.into(),
        None => ts.into(),
    }
}

/// Where each row's "⋯" was last drawn, so its menu opens under it from the keyboard too
/// (`kit::menu::At::Below`).
pub type Anchors =
    Rc<std::cell::RefCell<std::collections::HashMap<String, gpui::Bounds<gpui::Pixels>>>>;

/// `el` (a row's "⋯"), remembering where it is drawn under `key`.
pub fn anchored(anchors: &Anchors, key: String, el: impl IntoElement) -> gpui::Div {
    let a = anchors.clone();
    div().relative().child(el).child(
        gpui::canvas(
            move |bounds, _, _| {
                a.borrow_mut().insert(key, bounds);
            },
            |_, _, _, _| {},
        )
        .absolute()
        .inset_0(),
    )
}

/// Under the "⋯" drawn as `key`, or in the middle of the window when it is not on screen.
pub fn below(anchors: &Anchors, key: &str, window: &Window) -> kit::menu::At {
    let bounds = anchors.borrow().get(key).copied().unwrap_or_else(|| {
        let size = window.viewport_size();
        gpui::Bounds::new(
            gpui::point(size.width / 2., size.height / 3.),
            gpui::size(gpui::px(1.), gpui::px(1.)),
        )
    });
    kit::menu::At::Below(bounds)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn data(pairs: &[(&'static str, Value)]) -> Data {
        let mut d = Data::default();
        for (k, v) in pairs {
            d.answer(k, Ok(v.clone()));
        }
        d
    }

    #[test]
    fn every_route_finds_its_section_and_tab() {
        assert_eq!(section_of("rules/rename").unwrap().label, "Rules");
        assert_eq!(tab_of("rules/rename").unwrap().label, "Rename");
        assert_eq!(section_of("categories/ai").unwrap().key, "categories");
        assert_eq!(section_of("audit/req-1").unwrap().label, "Audit log");
        assert_eq!(section_of("security").unwrap().label, "Your account");
        assert_eq!(section_of("security/server").unwrap().label, "Security");
        assert!(section_of("nowhere").is_none());
        assert!(admin_only("categories/ai"));
        assert!(admin_only("users"));
        assert!(!admin_only("agents/devices"));
        assert!(!admin_only("connections"));
    }

    #[test]
    fn every_settings_route_the_app_has_is_a_section_or_a_tab() {
        for (key, _) in crate::nav::SETTINGS_SECTIONS {
            assert!(section_of(key).is_some(), "{key} has no section");
        }
    }

    #[test]
    fn states_in_the_webs_words() {
        let d = data(&[
            ("ai", json!({"configured": false})),
            (
                "rules",
                json!([{"state": "active"}, {"state": "draft"}, {"state": "active"}]),
            ),
            (
                "prices",
                json!({"symbols": [{"stale": false}, {"stale": true}]}),
            ),
            (
                "tokens",
                json!([{"kind": "api", "last_used_at": null}, {"kind": "session"}]),
            ),
            ("users", json!([{}])),
            (
                "config",
                json!({"values": {"timezone": "UTC", "session_ttl_days": 30, "oidc_enabled": false}}),
            ),
            ("audit", json!({"items": []})),
        ]);
        let state = |k| section_state(k, &d, None, 0).1.map(|s| s.text);
        assert_eq!(state("categories").unwrap(), "AI off");
        assert_eq!(state("rules").unwrap(), "2 rules · 1 draft to review");
        assert_eq!(state("market-data").unwrap(), "1 of 2 prices stale");
        assert_eq!(state("agents").unwrap(), "1 token · never used");
        assert_eq!(state("users").unwrap(), "1 user");
        let some = data(&[(
            "users",
            json!([{"disabled_at": null}, {"disabled_at": "2026-12-27T10:00:00Z"}]),
        )]);
        assert_eq!(
            section_state("users", &some, None, 0).1.unwrap().text,
            "2 users · 1 disabled"
        );
        assert_eq!(state("general").unwrap(), "UTC");
        assert_eq!(
            state("security/server").unwrap(),
            "Password sign-in · 30-day sessions"
        );
        assert_eq!(state("audit").unwrap(), "No changes yet");
        assert_eq!(state("security"), None);
        let empty = data(&[("prices", json!({"symbols": []}))]);
        assert_eq!(
            section_state("market-data", &empty, None, 0)
                .1
                .unwrap()
                .text,
            "No symbols to price"
        );
        assert_eq!(section_state("rules", &empty, None, 0), (None, None));
    }

    #[test]
    fn a_device_without_the_role_reads_what_a_section_needs() {
        assert_eq!(
            without_role_words("Users"),
            "Users needs your account's permissions on this device."
        );
    }

    #[test]
    fn a_member_reads_who_manages_a_section() {
        assert_eq!(
            managed_words("Users"),
            "Users is managed by an administrator. Ask an admin of this Purser to change it."
        );
    }
}
