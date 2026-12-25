//! The window: the shell every page lives in (issue #3, DESIGN.md §6, §8).
//!
//! ```text
//! ┌───────────────────────────── header bar (client-side decorations only) ─┐
//! │ sidebar  │ agent bar                                       │ agent      │
//! │          ├─────────────────────────────────────────────────┤ panel      │
//! │          │ page (pages::Page)                              │ (docked,   │
//! │          │                                                 │ resizable) │
//! ├──────────┴─────────────────────────────────────────────────┴────────────┤
//! │ status line                                                             │
//! └─────────────────────────────────────────────────────────────────────────┘
//!   overlays: command palette (Ctrl+K), all keys (?)
//! ```
//!
//! Until a server is connected and signed in, the Connect screen ([`connect_screen`],
//! DESIGN.md §3) takes the place of the sidebar, agent bar, page and agent panel; the status
//! line stays.
//!
//! The shell's root element carries the [`commands::SHELL`] key context and handles the
//! app-wide commands. Page commands are handled by the page (deeper in the focus path, so it
//! wins); a page command the page does not offer falls through to the shell, which ignores it.
//! Focus moves with Tab and Shift+Tab across the regions (sidebar, agent bar, page, agent panel,
//! status line); inside a list, j/k and the arrows move.

pub mod about;
pub mod agent_bar;
pub mod agent_cards;
pub mod agent_panel;
pub mod agent_view;
pub mod ask;
pub mod chrome;
pub mod connect_screen;
pub mod history;
pub mod keys_help;
pub mod palette;
pub mod sidebar;
pub mod state;
pub mod status_line;

use crate::agent::api::Mode;
use crate::agent::store::{AgentStore, StoreEvent, StoreGlobal};
use crate::appearance::{self, Appearance, hsla, tokens};
use crate::commands::{
    self, About, AccountOptions, AddAccount, AddAsset, AddItem, Ask, AskAboutPage, CommandId,
    CopyLogs, Dismiss, FocusNext, FocusPrev, GoBack, GoForward, GoToAccounts, GoToBillsAndIncome,
    GoToNeedsAttention, GoToOverview, GoToSettingsSection, HaveChange, OpenPalette, Quit,
    Reconcile, RecordBalance, RenameAccount, Search, SearchEveryAccount, ShowKeys, SignInAgain,
    SignOut, SyncNow, ToggleAgentPanel, ToggleChart, ToggleFavorite, YourAccount,
};
use crate::commands::{ExportSales, SetTarget, WhatIfSell};
use crate::config::{Config, StartPage};
use crate::nav::Route;
use crate::pages::{self, PageHandle};
use crate::report;
use agent_cards::{AgentPopover, CardEvent, PopoverKind};
use agent_panel::{AgentPanel, Anchor, AskKind};
use ask::{AskEvent, AskPopover};
use chrome::Chrome;
use connect_screen::ConnectScreen;
use gpui::Focusable as _;
use gpui::{
    AnimationExt as _, App, AppContext as _, ClipboardItem, Context, Entity, FocusHandle, Global,
    IntoElement, MouseMoveEvent, MouseUpEvent, Render, Role, WeakEntity, Window, WindowAppearance,
    div, prelude::*,
};
use keys_help::{KeysHelp, KeysHelpEvent};
use palette::{Entries, Palette, PaletteEntry, PaletteEvent};
use sidebar::{Sidebar, SidebarEvent};
use state::AppState;

/// A drill-down: a page opened from a report or a list to look closer, which Esc leaves as
/// well as Back (a report's filtered transactions, a holding, a settings section).
fn is_drill(from: &Route, to: &Route) -> bool {
    match (from, to) {
        (Route::Spending, Route::Transactions { query }) => !query.is_empty(),
        (Route::Investments | Route::AccountHoldings { .. }, Route::Holding { .. }) => true,
        (Route::Settings { section }, Route::Settings { section: next }) => {
            section.is_empty() && !next.is_empty()
        }
        _ => false,
    }
}

/// The question before Sign in again: Signed-in devices' own, and what to choose next.
const SIGN_IN_AGAIN_ASKS: &str = "Sign out this device? Purser asks you to sign in again: choose \
     Allow there to let this device use your account's permissions.";

/// The overlay on top of the window, if any.
enum Overlay {
    Palette(Entity<Palette>),
    Keys(Entity<KeysHelp>),
    /// The Ask popover.
    Ask(Entity<AskPopover>),
    /// The agent group's popovers: the queue, the connect steps, the disconnected card.
    Agent(Entity<AgentPopover>),
    /// About Purser.
    About(Entity<about::About>),
    /// The question before Sign in again; its Cancel's focus.
    SignInAgain(FocusHandle),
}

/// A page the history keeps alive (the nearest one each way) and the focus it had.
struct Kept {
    page: Box<dyn PageHandle>,
    focus: Option<FocusHandle>,
}

pub struct Shell {
    state: Entity<AppState>,
    sidebar: Entity<Sidebar>,
    store: Entity<AgentStore>,
    connect: Entity<ConnectScreen>,
    /// The Connect screen was showing at the last session change.
    connecting: bool,
    agent: Entity<AgentPanel>,
    /// The pointer is over the agent button while the agent is away: the disconnected card shows.
    hover_card: bool,
    page: Box<dyn PageHandle>,
    /// Back and Forward (L80). Only the nearest page each way stays alive; the others keep
    /// their route and view, so hidden pages do not keep their reads.
    history: history::History<Kept>,
    /// The page shown was opened as a drill-down: Esc goes back too.
    drill: bool,
    overlay: Option<Overlay>,
    /// Where the focus goes back to when an overlay closes.
    return_focus: Option<FocusHandle>,
    /// An account named by `PURSER_START`, opened once the accounts are known.
    pending_start: Option<String>,
    chrome: Option<(Chrome, f32)>,
    /// A short message over the page (e.g. "Logs copied", or why a command cannot run here), and
    /// the count that lets only the newest one clear itself.
    notice: Option<String>,
    notice_count: u64,
    /// The open agent panel overlays the page (L55): the window is too narrow to dock it beside
    /// the register's narrowest complete row. Set each frame; Esc closes the panel only then.
    panel_overlays: bool,
    /// The mode last reported to the desktop suite, while the panel was open.
    panel_mode_reported: Option<bool>,
    /// The narrowest complete register row the panel must leave docked, as last measured.
    panel_row: gpui::Pixels,
}

/// How long a status-line notice stays.
const NOTICE_SECONDS: u64 = 6;

/// The shell's handle for [`navigate`].
struct ShellGlobal(WeakEntity<Shell>);
impl Global for ShellGlobal {}

/// Go to `route` (pages call this to open an account, a bill, …). Deferred to the end of the
/// current update, because the page that asks is usually being updated itself.
pub fn navigate(route: Route, window: &mut Window, cx: &mut App) {
    let shell = cx.try_global::<ShellGlobal>().and_then(|g| g.0.upgrade());
    if let Some(shell) = shell {
        window.defer(cx, move |window, cx| {
            shell.update(cx, |s, cx| s.go(route, window, cx))
        });
    }
}

fn with_shell(
    window: &mut Window,
    cx: &mut App,
    f: impl FnOnce(&mut Shell, &mut Window, &mut Context<Shell>) + 'static,
) {
    let shell = cx.try_global::<ShellGlobal>().and_then(|g| g.0.upgrade());
    if let Some(shell) = shell {
        window.defer(cx, move |window, cx| {
            shell.update(cx, |s, cx| f(s, window, cx))
        });
    }
}

/// Open the Ask popover on `anchors` (or add them to the open one). [`agent_panel::ask`] calls
/// this; pages ask through that.
pub fn compose(mode: Mode, anchors: Vec<Anchor>, window: &mut Window, cx: &mut App) {
    with_shell(window, cx, move |s, w, cx| {
        s.compose(mode, anchors, None, w, cx)
    });
}

/// Open the Ask popover with its message filled in (an answer's suggested change).
pub fn compose_with_text(
    mode: Mode,
    anchors: Vec<Anchor>,
    text: String,
    window: &mut Window,
    cx: &mut App,
) {
    report::event(
        cx,
        "agent_suggested_change",
        serde_json::json!({"text": text}),
    );
    with_shell(window, cx, move |s, w, cx| {
        s.compose(mode, anchors, Some(text), w, cx)
    });
}

/// Open one of the agent group's popovers.
pub fn open_agent_popover(kind: PopoverKind, window: &mut Window, cx: &mut App) {
    with_shell(window, cx, move |s, w, cx| {
        s.open_agent_popover(kind, w, cx)
    });
}

/// Take the person to an answer's reference: its row on this page, else its account page.
pub fn reveal(kind: &str, id: &str, window: &mut Window, cx: &mut App) {
    let (kind, id) = (kind.to_string(), id.to_string());
    with_shell(window, cx, move |s, w, cx| s.reveal(&kind, &id, w, cx));
}

/// "Sign in again…" (L113): ask, then do what Sign out does, which ends on the sign-in screen.
/// Deferred, as the notices that offer it are drawn by the page being updated.
pub fn sign_in_again(window: &mut Window, cx: &mut App) {
    with_shell(window, cx, |s, w, cx| s.ask_sign_in_again(w, cx));
}

/// Say something over the page in a notice that closes by itself (L81): an item an agent chip
/// names that cannot be opened.
pub fn notice(words: impl Into<String>, window: &mut Window, cx: &mut App) {
    let words = words.into();
    with_shell(window, cx, move |s, _, cx| s.show_notice(words, cx));
}

/// Keep filters, row selection and keyboard focus on the view that opened the selection.
pub fn leave_selection(window: &mut Window, cx: &mut App) {
    with_shell(window, cx, |s, w, cx| {
        if s.history.back_len() > 0 {
            s.step(false, w, cx);
        } else {
            s.go(Route::NeedsAttention { type_key: None }, w, cx);
        }
    });
}

/// Use the register's single editor from Transactions and Search.
pub fn edit_transaction(route: Route, id: &str, window: &mut Window, cx: &mut App) {
    let id = id.to_owned();
    with_shell(window, cx, move |s, w, cx| {
        s.go(route, w, cx);
        if let Ok(page) = s.page.view().downcast::<pages::account::AccountPage>() {
            page.update(cx, |p, cx| p.edit_transaction(&id, w, cx));
        }
    });
}

pub fn feed_settings(route: Route, window: &mut Window, cx: &mut App) {
    with_shell(window, cx, move |s, w, cx| {
        s.go(route, w, cx);
        if let Ok(page) = s.page.view().downcast::<pages::account::AccountPage>() {
            page.update(cx, |p, cx| p.open_feed_settings(w, cx));
        }
    });
}

pub fn add_transaction(route: Route, window: &mut Window, cx: &mut App) {
    with_shell(window, cx, move |s, w, cx| {
        s.go(route, w, cx);
        if let Ok(page) = s.page.view().downcast::<pages::account::AccountPage>() {
            page.update(cx, |p, cx| p.open_add_from_transactions(w, cx));
        }
    });
}

/// Open `route` (an account's page) at transaction `id`, selected: a search result.
pub fn open_transaction(route: Route, id: &str, window: &mut Window, cx: &mut App) {
    let id = id.to_string();
    with_shell(window, cx, move |s, w, cx| {
        s.go(route, w, cx);
        s.page.open_transaction(&id, w, cx);
    });
}

/// Show or hide the disconnected card while the pointer is over the agent button.
pub fn set_agent_hover(hovered: bool, window: &mut Window, cx: &mut App) {
    with_shell(window, cx, move |s, _, cx| {
        let away =
            s.store.read(cx).agent_state() == Some(crate::agent::api::AgentState::Disconnected);
        let show = hovered && away && s.overlay.is_none();
        if show != s.hover_card {
            s.hover_card = show;
            cx.notify();
        }
    });
}

/// Run `f` on the agent panel.
pub fn with_panel(cx: &mut App, f: impl FnOnce(&mut AgentPanel, &mut Context<AgentPanel>)) {
    let shell = cx.try_global::<ShellGlobal>().and_then(|g| g.0.upgrade());
    if let Some(shell) = shell {
        let panel = shell.read(cx).agent.clone();
        panel.update(cx, f);
    }
}

/// Start the app's globals (theme, report) and build the shell. `main.rs` calls this inside the
/// window; the in-process tests call it with `watch_desktop` off.
pub fn build(config: Config, window: &mut Window, cx: &mut App) -> Entity<Shell> {
    cx.set_global(report::Report::new(config.report.clone()));
    report::event(
        cx,
        "started",
        serde_json::json!({"version": env!("CARGO_PKG_VERSION")}),
    );
    let dark = matches!(
        window.appearance(),
        WindowAppearance::Dark | WindowAppearance::VibrantDark
    );
    appearance::init(dark, config.watch_desktop, cx);
    crate::live::init(cx);
    cx.new(|cx| Shell::new(config, window, cx))
}

impl Shell {
    fn new(config: Config, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let start = config.start.clone();
        let state = cx.new(|_| AppState::new(config));
        let sidebar = cx.new(|cx| Sidebar::new(state.clone(), window, cx));
        let connect = cx.new(|cx| ConnectScreen::new(state.clone(), window, cx));
        let store = cx.new(|cx| AgentStore::new(state.clone(), cx));
        cx.set_global(StoreGlobal(store.downgrade()));
        let agent = cx.new(|cx| AgentPanel::new(store.clone(), window, cx));
        cx.set_global(ShellGlobal(cx.entity().downgrade()));
        cx.observe(&store, |_, _, cx| cx.notify()).detach();
        cx.subscribe_in(&store, window, |this, _, ev: &StoreEvent, window, cx| {
            if let StoreEvent::Changed { entities, agent } = ev {
                this.page
                    .entities_changed(entities, agent.as_deref(), window, cx);
            }
        })
        .detach();

        cx.subscribe_in(
            &sidebar,
            window,
            |this, _, ev: &SidebarEvent, window, cx| match ev {
                SidebarEvent::Navigate(r) => this.go(r.clone(), window, cx),
                SidebarEvent::Search(q) => this.go(Route::Search { query: q.clone() }, window, cx),
                SidebarEvent::SignOut => this.sign_out(window, cx),
                SidebarEvent::OpenPalette => this.open_palette(window, cx),
                SidebarEvent::About => this.open_about(window, cx),
            },
        )
        .detach();
        // A refresh keeps its Grant. A sign-out or replacement must drop the
        // whole page, including drafts, one-time credentials and pending reads.
        let mut previous = state.read(cx).api.as_ref().map(std::sync::Arc::downgrade);
        cx.observe_in(&state, window, move |this, state, window, cx| {
            let current = state.read(cx).api.as_ref().map(std::sync::Arc::downgrade);
            if previous
                .as_ref()
                .is_some_and(|old| !current.as_ref().is_some_and(|new| old.ptr_eq(new)))
            {
                this.pending_start = None;
                // L67: a sign-in change discards the previous pages; Back cannot reach them.
                this.history.clear();
                this.drill = false;
                this.notice = None;
                this.return_focus = None;
                this.close_overlay(false, window, cx);
                this.page = pages::open(&Route::Overview, &this.state, window, cx);
                this.sidebar
                    .update(cx, |s, cx| s.set_current(Route::Overview, cx));
                this.publish_nav(cx);
            }
            previous = current;
            this.session_changed(window, cx)
        })
        .detach();
        cx.observe(&agent, |_, _, cx| cx.notify()).detach();
        // Live updates: the session's own reads and the token, then the status line.
        let live = crate::live::hub(cx);
        cx.subscribe(&live, |this, _, ev: &crate::live::LiveEvent, cx| {
            this.state.update(cx, |s, cx| s.on_live(ev, cx));
            cx.notify();
        })
        .detach();
        // Whether the desktop gives this window the keyboard (evidence for the desktop suite).
        cx.observe_window_activation(window, |_, window, cx| {
            report::event(
                cx,
                "window_active",
                serde_json::json!({"active": window.is_window_active()}),
            );
        })
        .detach();
        cx.observe_window_appearance(window, |_, window, cx| {
            let dark = matches!(
                window.appearance(),
                WindowAppearance::Dark | WindowAppearance::VibrantDark
            );
            appearance::set_system_dark(dark, cx);
        })
        .detach();

        let (route, pending_start) = match start {
            Some(StartPage::Route(r)) => (r, None),
            Some(StartPage::AccountNamed(n)) => (Route::Overview, Some(n)),
            None => (Route::Overview, None),
        };
        let page = pages::open(&route, &state, window, cx);
        // The sidebar starts on Overview; a start page elsewhere must be marked there too.
        sidebar.update(cx, |s, cx| s.set_current(route.clone(), cx));
        window.focus(&page.focus_handle(cx), cx);
        report::event(
            cx,
            "page_shown",
            serde_json::json!({"route": route.kind(), "title": route.title()}),
        );
        let connecting = state.read(cx).step.shows_screen();
        let mut this = Shell {
            state: state.clone(),
            sidebar,
            store,
            connect,
            connecting,
            agent,
            hover_card: false,
            page,
            history: history::History::default(),
            drill: false,
            overlay: None,
            return_focus: None,
            pending_start,
            chrome: None,
            notice: None,
            notice_count: 0,
            panel_overlays: false,
            panel_mode_reported: None,
            panel_row: gpui::px(0.0),
        };
        this.session_changed(window, cx);
        this.publish_nav(cx);
        state.update(cx, |s, cx| s.start(cx));
        this
    }

    pub fn connect_screen(&self) -> &Entity<ConnectScreen> {
        &self.connect
    }

    pub fn state(&self) -> &Entity<AppState> {
        &self.state
    }

    pub fn sidebar(&self) -> &Entity<Sidebar> {
        &self.sidebar
    }

    pub fn agent(&self) -> &Entity<AgentPanel> {
        &self.agent
    }

    /// Whether the open agent panel lies over the page rather than beside it (L55), as last
    /// drawn.
    pub fn agent_panel_overlays(&self) -> bool {
        self.panel_overlays
    }

    /// The narrowest complete register row a docked agent panel must leave (L55), as last
    /// measured.
    pub fn agent_panel_row(&self) -> gpui::Pixels {
        self.panel_row
    }

    pub fn agent_store(&self) -> &Entity<AgentStore> {
        &self.store
    }

    /// Synthetic data only: the in-memory server's agent has been heard from, so the agent tools
    /// ask instead of showing the connect steps (tests, and `PURSER_SYNTHETIC_AGENT`'s start).
    pub fn connect_synthetic_agent(&self, cx: &mut App) {
        let store = self.store.clone();
        if let Some(fake) = store.read(cx).fake() {
            fake.connect();
            store.update(cx, |s, cx| s.refresh_all(cx));
        }
    }

    /// The open Ask popover's mode and the first chip's words (tests).
    pub fn question(&self, cx: &App) -> Option<(Mode, String)> {
        self.compose_state(cx)
            .map(|(m, a)| (m, a.first().map(|a| a.label.clone()).unwrap_or_default()))
    }

    /// The open Ask popover's mode and chips (tests).
    pub fn compose_state(&self, cx: &App) -> Option<(Mode, Vec<Anchor>)> {
        match &self.overlay {
            Some(Overlay::Ask(a)) => {
                let a = a.read(cx);
                Some((a.mode, a.items.clone()))
            }
            _ => None,
        }
    }

    pub fn ask_popover(&self) -> Option<Entity<AskPopover>> {
        match &self.overlay {
            Some(Overlay::Ask(a)) => Some(a.clone()),
            _ => None,
        }
    }

    /// The open agent popover's kind (tests).
    pub fn agent_popover(&self, cx: &App) -> Option<PopoverKind> {
        match &self.overlay {
            Some(Overlay::Agent(a)) => Some(a.read(cx).kind),
            _ => None,
        }
    }

    pub fn route(&self, cx: &App) -> Route {
        self.page.route(cx)
    }

    pub fn page_focus(&self, cx: &App) -> FocusHandle {
        self.page.focus_handle(cx)
    }

    /// The page's view, to downcast to its type (tests).
    pub fn page_view(&self) -> gpui::AnyView {
        self.page.view()
    }

    /// The palette's entries while it is open (tests).
    pub fn palette_entries(&self, cx: &App) -> Option<Entries> {
        match &self.overlay {
            Some(Overlay::Palette(p)) => Some(p.read(cx).entries().clone()),
            _ => None,
        }
    }

    pub fn keys_open(&self) -> bool {
        matches!(self.overlay, Some(Overlay::Keys(_)))
    }

    fn agent_name(&self, cx: &App) -> String {
        self.store.read(cx).agent_name()
    }

    /// Where Back and Forward go, for every page header (`kit::page_header::NavState`).
    fn publish_nav(&self, cx: &mut Context<Self>) {
        let nav = crate::kit::page_header::NavState {
            back: self.history.back_route().map(Route::title),
            forward: self.history.forward_route().map(Route::title),
        };
        if cx.try_global::<crate::kit::page_header::NavState>() != Some(&nav) {
            cx.set_global(nav);
        }
    }

    /// Show `page`, as the history or a visit hands it over, with the focus where it was.
    fn show(
        &mut self,
        page: Box<dyn PageHandle>,
        focus: Option<FocusHandle>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Box<dyn PageHandle> {
        let left = std::mem::replace(&mut self.page, page);
        left.set_hidden(true, cx);
        self.page.set_hidden(false, cx);
        let route = self.page.route(cx);
        report::event(
            cx,
            "page_shown",
            serde_json::json!({"route": route.kind(), "title": route.title()}),
        );
        self.sidebar.update(cx, |s, cx| s.set_current(route, cx));
        window.focus(&focus.unwrap_or_else(|| self.page.focus_handle(cx)), cx);
        cx.notify();
        left
    }

    fn go(&mut self, route: Route, window: &mut Window, cx: &mut Context<Self>) {
        self.close_overlay(false, window, cx);
        if self.page.route(cx) != route {
            let from = self.page.route(cx);
            let view = self.page.save_view(window, cx);
            let focus = window.focused(cx);
            let next = pages::open(&route, &self.state, window, cx);
            let left = self.show(next, None, window, cx);
            let mut entry =
                history::Entry::new(from.clone(), view, Some(Kept { page: left, focus }));
            entry.drill = self.drill;
            self.history.visit(entry);
            self.drill = is_drill(&from, &route);
            self.publish_nav(cx);
            return;
        }
        self.sidebar.update(cx, |s, cx| s.set_current(route, cx));
        window.focus(&self.page.focus_handle(cx), cx);
        cx.notify();
    }

    /// Back (`forward` false) or Forward: the page as it was left (L80). Nowhere to go says so.
    fn step(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.close_overlay(false, window, cx);
        let current = history::Entry {
            route: self.page.route(cx),
            view: self.page.save_view(window, cx),
            kept: None,
            drill: self.drill,
        };
        let focus = window.focused(cx);
        let target = if forward {
            self.history.forward(current)
        } else {
            self.history.back(current)
        };
        let Some(target) = target else {
            self.show_notice(
                if forward {
                    "There is no page to go forward to."
                } else {
                    "There is no page before this one."
                }
                .into(),
                cx,
            );
            return;
        };
        report::event(
            cx,
            "history",
            serde_json::json!({"forward": forward, "route": target.route.kind(),
                               "kept": target.kept.is_some(), "view": target.view.is_some()}),
        );
        let left = match target.kept {
            Some(Kept { page, focus }) => self.show(page, focus, window, cx),
            None => {
                let page = pages::open(&target.route, &self.state, window, cx);
                let left = self.show(page, None, window, cx);
                if let Some(view) = target.view {
                    self.page.restore_view(view, window, cx);
                }
                left
            }
        };
        self.history.keep(!forward, Kept { page: left, focus });
        self.drill = target.drill;
        self.publish_nav(cx);
    }

    fn session_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let session = self.state.read(cx).session.clone();
        let connecting = self.state.read(cx).step.shows_screen();
        if connecting != self.connecting {
            self.connecting = connecting;
            self.close_overlay(false, window, cx);
            if !connecting {
                window.focus(&self.page.focus_handle(cx), cx);
            }
        }
        if let Some(name) = self.pending_start.clone()
            && session.accounts_loaded
        {
            self.pending_start = None;
            if let Some(a) = session.account_named(&name) {
                let route = Route::Account {
                    id: a.id.clone(),
                    name: a.name.clone(),
                };
                self.go(route, window, cx);
            }
        }
        // An account page goes back to Overview when the accounts are gone (signed out). An
        // account hidden or closed while it is shown stays, with its tag, as on the web (S1).
        if let Route::Account { .. } = self.page.route(cx)
            && !session.accounts_loaded
            && self.pending_start.is_none()
        {
            self.go(Route::Overview, window, cx);
        }
        cx.notify();
    }

    /// "Copy logs" (DESIGN.md §13): the bug-report text on the clipboard, and a notice that says
    /// so. Nothing is sent anywhere; the person pastes it into their report.
    fn copy_logs(&mut self, cx: &mut Context<Self>) {
        use purser_release::logs;
        let context = logs::ReportContext::from_env(state::server_version());
        let words = match logs::log_dir()
            .map(|dir| logs::bug_report(&dir, &context, logs::MAX_LOG_BYTES))
        {
            Some(Ok(text)) => {
                report::event(
                    cx,
                    "logs_copied",
                    serde_json::json!({"bytes": text.len(), "first_line": text.lines().next()}),
                );
                cx.write_to_clipboard(ClipboardItem::new_string(text));
                "Logs copied: paste them into your bug report".to_string()
            }
            Some(Err(e)) => format!("Could not read the logs: {e}"),
            None => "Could not find the logs: no home folder is set".to_string(),
        };
        self.show_notice(words, cx);
    }

    fn show_notice(&mut self, words: String, cx: &mut Context<Self>) {
        self.notice_count += 1;
        let count = self.notice_count;
        self.notice = Some(words);
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_secs(NOTICE_SECONDS))
                .await;
            this.update(cx, |this, cx| {
                if this.notice_count == count {
                    this.notice = None;
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn sign_out(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.state.update(cx, |s, cx| s.sign_out(cx));
        self.go(Route::Overview, window, cx);
        // L67: the next person cannot go back into this one's pages.
        self.history.clear();
        self.drill = false;
        self.publish_nav(cx);
    }

    // ---- agent -----------------------------------------------------------------------------------

    fn ask(&mut self, kind: AskKind, window: &mut Window, cx: &mut Context<Self>) {
        let anchors = match kind {
            AskKind::Page => vec![Anchor::page(&self.page.route(cx))],
            _ => self.page.anchors(window, cx),
        };
        agent_panel::ask(kind, anchors, window, cx);
    }

    /// Open the Ask popover on `anchors`; with it already open, add them to its chips.
    fn compose(
        &mut self,
        mode: Mode,
        anchors: Vec<Anchor>,
        text: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(Overlay::Ask(a)) = &self.overlay
            && text.is_none()
        {
            a.update(cx, |a, cx| a.add(anchors, cx));
            return;
        }
        self.close_overlay(false, window, cx);
        self.return_focus = window
            .focused(cx)
            .or_else(|| Some(self.page.focus_handle(cx)));
        let route = self.page.route(cx);
        let (path, filters) = agent_panel::web_route(&route);
        let view = Some(crate::agent::api::View {
            route: path,
            filters,
        });
        let store = self.store.clone();
        let popover = cx.new(|cx| AskPopover::new(mode, anchors, text, view, store, window, cx));
        cx.subscribe_in(
            &popover,
            window,
            |this, popover, ev: &AskEvent, window, cx| match ev {
                AskEvent::Close => {
                    this.close_overlay(true, window, cx);
                }
                AskEvent::AddItem => {
                    let (mode, items) = {
                        let p = popover.read(cx);
                        (p.mode, p.items.clone())
                    };
                    this.close_overlay(true, window, cx);
                    agent_panel::start_adding(mode, items, cx);
                    cx.notify();
                }
            },
        )
        .detach();
        report::event(cx, "overlay", serde_json::json!({"open": "ask"}));
        self.overlay = Some(Overlay::Ask(popover));
        cx.notify();
    }

    fn open_agent_popover(
        &mut self,
        kind: PopoverKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let restore = self.return_focus.clone();
        self.close_overlay(false, window, cx);
        self.hover_card = false;
        self.return_focus = restore
            .or_else(|| window.focused(cx))
            .or_else(|| Some(self.page.focus_handle(cx)));
        let store = self.store.clone();
        let popover = cx.new(|cx| AgentPopover::new(kind, store, window, cx));
        cx.subscribe_in(
            &popover,
            window,
            |this, _, ev: &CardEvent, window, cx| match ev {
                CardEvent::Close => {
                    this.close_overlay(true, window, cx);
                }
                CardEvent::Switch(k) => this.open_agent_popover(*k, window, cx),
            },
        )
        .detach();
        let name = match kind {
            PopoverKind::Queue => "queue",
            PopoverKind::Connect => "connect",
            PopoverKind::Disconnected => "disconnected",
        };
        report::event(cx, "overlay", serde_json::json!({"open": name}));
        self.overlay = Some(Overlay::Agent(popover));
        cx.notify();
    }

    /// A reference chip: focus its row on this page, else go to its account (and the row).
    fn reveal(&mut self, kind: &str, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        report::event(
            cx,
            "agent_reference",
            serde_json::json!({"kind": kind, "id": id}),
        );
        if self.page.reveal(kind, id, window, cx) {
            return;
        }
        match kind {
            // A schedule opens its form on Bills & income, as Needs attention's Edit schedule does.
            "schedule" => self.go(Route::EditSchedule { id: id.into() }, window, cx),
            "account" => {
                let name = self
                    .state
                    .read(cx)
                    .session
                    .account(id)
                    .map(|a| a.name.clone());
                if let Some(name) = name {
                    self.go(
                        Route::Account {
                            id: id.into(),
                            name,
                        },
                        window,
                        cx,
                    );
                }
            }
            "budget" => self.go(Route::Budgets, window, cx),
            "category" | "rule" => self.go(
                Route::Settings {
                    section: if kind == "category" {
                        "categories"
                    } else {
                        "rules"
                    }
                    .into(),
                },
                window,
                cx,
            ),
            "holding" => {
                let Some(api) = self.state.read(cx).api.clone() else {
                    return;
                };
                let id = id.to_owned();
                let handle = window.window_handle();
                let server = crate::register::Backend::Server(api.clone());
                crate::pages::account::send(
                    server,
                    "GET",
                    "/holdings".into(),
                    None,
                    cx,
                    move |sh, result, cx| {
                        if !sh
                            .state
                            .read(cx)
                            .api
                            .as_ref()
                            .is_some_and(|a| std::sync::Arc::ptr_eq(a, &api))
                        {
                            return;
                        }
                        let route = result
                            .ok()
                            .and_then(|v| {
                                let row = v.as_array()?.iter().find(|h| h["position_id"] == id)?;
                                Some(Route::Holding {
                                    account_id: row["account_id"].as_str()?.into(),
                                    symbol: row["symbol"].as_str()?.into(),
                                })
                            })
                            .unwrap_or(Route::Investments);
                        handle
                            .update(cx, |_, window, cx| navigate(route, window, cx))
                            .ok();
                    },
                );
            }
            "transaction" | "transaction-history" => {
                // "transaction-history": the row's History opens in its register's sheet.
                let history = kind == "transaction-history";
                let shell = cx.entity().downgrade();
                let tx = id.to_string();
                let handle = window.window_handle();
                self.store.update(cx, |s, cx| {
                    s.transaction_account(id, cx, move |r, cx| {
                        let Ok(Some(account)) = r else { return };
                        handle
                            .update(cx, |_, window, cx| {
                                shell
                                    .update(cx, |sh, cx| {
                                        let name = sh
                                            .state
                                            .read(cx)
                                            .session
                                            .account(&account)
                                            .map(|a| a.name.clone());
                                        if let Some(name) = name {
                                            sh.go(
                                                Route::Account {
                                                    id: account.clone(),
                                                    name,
                                                },
                                                window,
                                                cx,
                                            );
                                            sh.page.open_transaction(&tx, window, cx);
                                            if history
                                                && let Ok(page) =
                                                    sh.page
                                                        .view()
                                                        .downcast::<pages::account::AccountPage>()
                                            {
                                                page.update(cx, |p, cx| {
                                                    p.open_history_of(&tx, window, cx)
                                                });
                                            }
                                        }
                                    })
                                    .ok();
                            })
                            .ok();
                    })
                });
            }
            _ => {}
        }
    }

    fn toggle_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let had_focus = self.agent.read(cx).open
            && gpui::Focusable::focus_handle(self.agent.read(cx), cx).contains_focused(window, cx);
        self.agent.update(cx, |a, cx| a.toggle(window, cx));
        if had_focus {
            window.focus(&self.page.focus_handle(cx), cx);
        }
    }

    // ---- overlays ----------------------------------------------------------------------------------

    fn open_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.overlay, Some(Overlay::Palette(_))) {
            return;
        }
        self.close_overlay(false, window, cx);
        self.return_focus = window
            .focused(cx)
            .or_else(|| Some(self.page.focus_handle(cx)));
        let accounts: Vec<(String, String)> = self
            .state
            .read(cx)
            .session
            .all_accounts()
            .map(|a| (a.id.clone(), a.name.clone()))
            .collect();
        let page_commands = self.shell_page_commands(cx);
        let entries = Entries::build(
            &self.agent_name(cx),
            &page_commands,
            self.page.add_label(cx),
            &accounts,
        );
        let palette = cx.new(|cx| Palette::new(entries, window, cx));
        cx.subscribe_in(
            &palette,
            window,
            |this, _, ev: &PaletteEvent, window, cx| match ev {
                PaletteEvent::Dismissed => {
                    this.close_overlay(true, window, cx);
                }
                PaletteEvent::Run(entry) => {
                    let entry = entry.clone();
                    report::event(
                        cx,
                        "palette_run",
                        serde_json::json!({"entry": format!("{entry:?}")}),
                    );
                    this.close_overlay(true, window, cx);
                    match entry {
                        PaletteEntry::Navigate(route) => this.go(route, window, cx),
                        // Dispatch from the restored focus, so page commands reach the page.
                        PaletteEntry::Command(id) => window.defer(cx, move |window, cx| {
                            window.dispatch_action(commands::action(id), cx)
                        }),
                    }
                }
            },
        )
        .detach();
        report::event(cx, "overlay", serde_json::json!({"open": "palette"}));
        self.overlay = Some(Overlay::Palette(palette));
        cx.notify();
    }

    fn open_keys(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_overlay(false, window, cx);
        self.return_focus = window
            .focused(cx)
            .or_else(|| Some(self.page.focus_handle(cx)));
        let agent = self.agent_name(cx);
        let keys = cx.new(|cx| KeysHelp::new(&agent, window, cx));
        cx.subscribe_in(&keys, window, |this, _, _: &KeysHelpEvent, window, cx| {
            this.close_overlay(true, window, cx);
        })
        .detach();
        report::event(cx, "overlay", serde_json::json!({"open": "keys"}));
        self.overlay = Some(Overlay::Keys(keys));
        cx.notify();
    }

    fn open_about(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_overlay(false, window, cx);
        self.return_focus = window
            .focused(cx)
            .or_else(|| Some(self.page.focus_handle(cx)));
        let about = cx.new(|cx| about::About::new(window, cx));
        cx.subscribe_in(
            &about,
            window,
            |this, _, _: &about::AboutEvent, window, cx| {
                this.close_overlay(true, window, cx);
            },
        )
        .detach();
        report::event(cx, "overlay", serde_json::json!({"open": "about"}));
        self.overlay = Some(Overlay::About(about));
        cx.notify();
    }

    fn ask_sign_in_again(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_overlay(false, window, cx);
        self.return_focus = window
            .focused(cx)
            .or_else(|| Some(self.page.focus_handle(cx)));
        let cancel = cx.focus_handle();
        window.focus(&cancel, cx);
        report::event(cx, "overlay", serde_json::json!({"open": "sign-in-again"}));
        self.overlay = Some(Overlay::SignInAgain(cancel));
        cx.notify();
    }

    fn close_overlay(
        &mut self,
        restore_focus: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.overlay.take().is_none() {
            return false;
        }
        report::event(cx, "overlay", serde_json::json!({"open": null}));
        let back = self.return_focus.take();
        if restore_focus {
            let target = back.unwrap_or_else(|| self.page.focus_handle(cx));
            window.focus(&target, cx);
        }
        cx.notify();
        true
    }

    /// Esc: the topmost thing closes (an overlay), else pick mode ends, else the agent panel
    /// closes when it lies over the page (L55).
    fn dismiss(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.close_overlay(true, window, cx) {
            return;
        }
        if agent_panel::cancel_pick(cx) {
            report::event(cx, "pick_mode", serde_json::json!({"kind": null}));
            // Cancelling "+ add another item" goes back to the request as it was.
            if let Some((mode, items)) = agent_panel::take_adding(cx) {
                self.compose(mode, items, None, window, cx);
            }
            cx.notify();
            return;
        }
        if self.panel_overlays && self.agent.read(cx).open {
            self.toggle_panel(window, cx);
        } else if self.drill && self.history.back_len() > 0 {
            self.step(false, window, cx);
        }
    }

    /// Whether the open agent panel overlays the page (L55): docked, it would leave a register
    /// narrower than its narrowest complete row, the compact one L52 allows (with the cleared
    /// mark), in the UI font. One width for every page, so the panel keeps its mode from page to
    /// page. The room is the
    /// window's less the sidebar's; neither depends on the panel's mode, so the mode does not
    /// flip back and forth as the panel changes it.
    /// The page column's width: the window's less the sidebar's and a docked panel's (the agent
    /// bar fits its labels to it, issue #32).
    fn page_room(&self, docked: bool, window: &Window, cx: &App) -> gpui::Pixels {
        let width = sidebar::window_width(window);
        let rem = window.rem_size();
        let mut room = width - sidebar::width_for(gpui::rems(width / rem)).to_pixels(rem);
        if docked {
            room -= self.agent.read(cx).width_in(window.viewport_size().width) + agent_panel::EDGE;
        }
        room
    }

    fn panel_should_overlay(&mut self, window: &Window, cx: &mut App) -> bool {
        let width = sidebar::window_width(window);
        let rem = window.rem_size();
        let room = width - sidebar::width_for(gpui::rems(width / rem)).to_pixels(rem);
        let row =
            pages::account::compact_row_width(pages::columns::RowWidths::measure(window, cx), true);
        self.panel_row = row;
        let panel = self.agent.read(cx).width_in(window.viewport_size().width);
        agent_panel::overlays(room, panel, pages::account::register_inset(rem), row)
    }

    /// The agent panel over the page, at the window's right edge, sliding in from there (L55).
    fn overlaid_panel(&self, window: &Window, cx: &App) -> gpui::AnyElement {
        let width = self.agent.read(cx).width_in(window.viewport_size().width) + agent_panel::EDGE;
        let frame = div()
            .id("agent-panel-overlay")
            .debug_selector(|| "agent-panel-overlay".into())
            .absolute()
            .top_0()
            .bottom_0()
            .right_0()
            .occlude()
            .shadow_lg()
            .child(self.agent.clone());
        if Appearance::global(cx).reduced_motion {
            return frame.into_any_element();
        }
        frame
            .with_animation(
                "agent-panel-slide",
                gpui::Animation::new(std::time::Duration::from_millis(180))
                    .with_easing(gpui::ease_out_quint()),
                move |el, delta| el.right(-(width * (1.0 - delta))),
            )
            .into_any_element()
    }

    fn page_command(&mut self, id: CommandId, window: &mut Window, cx: &mut Context<Self>) {
        // Reached when the focus is outside the page: the page may still take it.
        if self.page.run_command(id, window, cx) {
            return;
        }
        report::event(
            cx,
            "command_unavailable",
            serde_json::json!({"command": format!("{id:?}"), "page": self.page.route(cx).kind()}),
        );
        // Nothing fails silently (§17.4): say why, where the person is looking.
        self.show_notice(unavailable_words(id, &self.page.route(cx)), cx);
    }

    /// Account options or Reconcile: the account page's own sheet.
    fn account_options(
        &mut self,
        task: Option<pages::account::options::Task>,
        id: CommandId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_overlay(false, window, cx);
        match self.page.view().downcast::<pages::account::AccountPage>() {
            Ok(page) => page.update(cx, |p, cx| p.account_options(task, window, cx)),
            Err(_) => self.page_command(id, window, cx),
        }
    }

    /// Add account or Add asset: the Accounts list with its form open.
    fn add_account(
        &mut self,
        task: pages::account::options::Task,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.go(Route::Accounts, window, cx);
        if let Ok(page) = self.page.view().downcast::<pages::accounts::AccountsPage>() {
            page.update(cx, |p, cx| p.open_create(task, window, cx));
        }
    }

    /// The commands this page offers through the shell (the palette lists them).
    fn shell_page_commands(&self, cx: &App) -> Vec<CommandId> {
        let mut ids = self.page.commands(cx).to_vec();
        if matches!(self.page.route(cx), Route::Account { .. }) {
            ids.extend([
                CommandId::AccountOptions,
                CommandId::Reconcile,
                CommandId::RenameAccount,
                CommandId::RecordBalance,
            ]);
            let account = self.page.view().downcast::<pages::account::AccountPage>();
            if account.is_ok_and(|p| p.read(cx).offers_favorite(cx)) {
                ids.push(CommandId::ToggleFavorite);
            }
        }
        ids
    }

    /// The commands that act only when signed in (or on synthetic data).
    fn signed_in_actions(
        &self,
        d: gpui::Stateful<gpui::Div>,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        d.on_action(cx.listener(|this, _: &GoToOverview, w, cx| this.go(Route::Overview, w, cx)))
            .on_action(cx.listener(|this, _: &GoToNeedsAttention, w, cx| {
                this.go(Route::NeedsAttention { type_key: None }, w, cx)
            }))
            .on_action(cx.listener(|this, _: &GoToBillsAndIncome, w, cx| {
                this.go(Route::BillsAndIncome, w, cx)
            }))
            .on_action(
                cx.listener(|this, _: &crate::commands::GoToTransactions, w, cx| {
                    this.go(
                        Route::Transactions {
                            query: String::new(),
                        },
                        w,
                        cx,
                    )
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::commands::GoToSpending, w, cx| {
                    this.go(Route::Spending, w, cx)
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::commands::GoToInvestments, w, cx| {
                    this.go(Route::Investments, w, cx)
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::commands::GoToBudgets, w, cx| {
                    this.go(Route::Budgets, w, cx)
                }),
            )
            .on_action(cx.listener(|this, _: &crate::commands::GoToImport, w, cx| {
                this.go(Route::Import, w, cx)
            }))
            .on_action(
                cx.listener(|this, _: &crate::commands::GoToSettings, w, cx| {
                    this.go(
                        Route::Settings {
                            section: String::new(),
                        },
                        w,
                        cx,
                    )
                }),
            )
            .on_action(cx.listener(|this, _: &GoToAccounts, w, cx| this.go(Route::Accounts, w, cx)))
            .on_action(cx.listener(|this, _: &SearchEveryAccount, w, cx| {
                this.close_overlay(false, w, cx);
                // On the Search page, its field; elsewhere the page with an empty field.
                if matches!(this.page.route(cx), Route::Search { .. }) {
                    this.page.run_command(CommandId::Search, w, cx);
                } else {
                    this.go(
                        Route::Search {
                            query: String::new(),
                        },
                        w,
                        cx,
                    );
                }
            }))
            .on_action(cx.listener(|this, _: &Ask, w, cx| this.ask(AskKind::Ask, w, cx)))
            .on_action(cx.listener(|this, _: &HaveChange, w, cx| this.ask(AskKind::Change, w, cx)))
            .on_action(cx.listener(|this, _: &AskAboutPage, w, cx| this.ask(AskKind::Page, w, cx)))
            .on_action(cx.listener(|this, _: &ToggleAgentPanel, w, cx| this.toggle_panel(w, cx)))
            .on_action(cx.listener(|this, _: &Search, w, cx| {
                this.close_overlay(false, w, cx);
                // The account page's register search, else every account's.
                if this.page.run_command(CommandId::Search, w, cx) {
                    return;
                }
                let sidebar = this.sidebar.clone();
                sidebar.update(cx, |s, cx| s.focus_search(w, cx));
            }))
            .on_action(
                cx.listener(|this, _: &AddItem, w, cx| {
                    this.page_command(CommandId::AddItem, w, cx)
                }),
            )
            .on_action(
                cx.listener(|this, _: &SyncNow, w, cx| {
                    this.page_command(CommandId::SyncNow, w, cx)
                }),
            )
            .on_action(cx.listener(|this, _: &ToggleChart, w, cx| {
                this.page_command(CommandId::ToggleChart, w, cx)
            }))
            .on_action(cx.listener(|this, _: &ToggleFavorite, w, cx| {
                this.page_command(CommandId::ToggleFavorite, w, cx)
            }))
            .on_action(cx.listener(|this, _: &WhatIfSell, w, cx| {
                this.page_command(CommandId::WhatIfSell, w, cx)
            }))
            .on_action(cx.listener(|this, _: &SetTarget, w, cx| {
                this.page_command(CommandId::SetTarget, w, cx)
            }))
            .on_action(cx.listener(|this, _: &ExportSales, w, cx| {
                this.page_command(CommandId::ExportSales, w, cx)
            }))
            .on_action(cx.listener(|this, _: &OpenPalette, w, cx| this.open_palette(w, cx)))
            .on_action(cx.listener(|this, _: &CopyLogs, _, cx| this.copy_logs(cx)))
            .on_action(cx.listener(|this, _: &SignOut, w, cx| this.sign_out(w, cx)))
            .on_action(cx.listener(|this, _: &SignInAgain, w, cx| this.ask_sign_in_again(w, cx)))
            .on_action(cx.listener(|this, _: &GoBack, w, cx| this.step(false, w, cx)))
            .on_action(cx.listener(|this, _: &GoForward, w, cx| this.step(true, w, cx)))
            .on_action(cx.listener(|this, a: &GoToSettingsSection, w, cx| {
                this.go(
                    Route::Settings {
                        section: a.0.clone(),
                    },
                    w,
                    cx,
                )
            }))
            .on_action(cx.listener(|this, _: &YourAccount, w, cx| {
                this.go(
                    Route::Settings {
                        section: "security".into(),
                    },
                    w,
                    cx,
                )
            }))
            .on_action(cx.listener(|this, _: &AddAccount, w, cx| {
                this.add_account(pages::account::options::Task::Add, w, cx)
            }))
            .on_action(cx.listener(|this, _: &AddAsset, w, cx| {
                this.add_account(pages::account::options::Task::Asset, w, cx)
            }))
            .on_action(cx.listener(|this, _: &AccountOptions, w, cx| {
                this.account_options(None, CommandId::AccountOptions, w, cx)
            }))
            .on_action(cx.listener(|this, _: &RenameAccount, w, cx| {
                this.account_options(
                    Some(pages::account::options::Task::Rename),
                    CommandId::RenameAccount,
                    w,
                    cx,
                )
            }))
            .on_action(cx.listener(|this, _: &RecordBalance, w, cx| {
                this.account_options(
                    Some(pages::account::options::Task::Record),
                    CommandId::RecordBalance,
                    w,
                    cx,
                )
            }))
            .on_action(cx.listener(|this, _: &Reconcile, w, cx| {
                this.account_options(
                    Some(pages::account::options::Task::Reconcile),
                    CommandId::Reconcile,
                    w,
                    cx,
                )
            }))
            // The mouse's side buttons are Back and Forward, as in every desktop app (L80).
            .on_mouse_down(
                gpui::MouseButton::Navigate(gpui::NavigationDirection::Back),
                cx.listener(|this, _, w, cx| this.step(false, w, cx)),
            )
            .on_mouse_down(
                gpui::MouseButton::Navigate(gpui::NavigationDirection::Forward),
                cx.listener(|this, _, w, cx| this.step(true, w, cx)),
            )
    }
}

/// Why `id` did nothing on `route`'s page: the command, and where it works.
pub fn unavailable_words(id: CommandId, route: &Route) -> String {
    let name = commands::spec(id).title("the agent");
    let name = name.trim_end_matches('…');
    let where_ = match id {
        CommandId::SyncNow => "on the Overview, the Accounts list and an account's page",
        CommandId::AddItem => "on pages that add something (an account's register, Bills & income)",
        CommandId::ToggleChart => "on an account's page",
        CommandId::ToggleFavorite => "on an account's page, with a server that has favorites",
        CommandId::AccountOptions | CommandId::Reconcile | CommandId::RenameAccount => {
            "on an account's page"
        }
        CommandId::RecordBalance => "on a loan's or an asset's page",
        CommandId::WhatIfSell => "on Investments and a holding's page",
        CommandId::SetTarget => "on Investments' Allocation",
        CommandId::ExportSales => "on Investments' Tax",
        CommandId::EditItem | CommandId::ShowOccurrences => "on Bills & income",
        _ => "on another page",
    };
    format!(
        "{name} is not available on {}. It works {where_}.",
        route.title()
    )
}

impl Render for Shell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = tokens(cx);
        let font = Appearance::global(cx).font.clone();
        let chrome = chrome::report_changes(&mut self.chrome, window, cx);
        let route = self.page.route(cx);
        let connecting = self.connecting;
        let title = if connecting {
            "Connect — Purser".to_string()
        } else {
            format!("{} — Purser", route.title())
        };
        window.set_window_title(&title);
        let agent_name = self.agent_name(cx);
        let overlays = !connecting && self.panel_should_overlay(window, cx);
        if !connecting && !self.agent.read(cx).chosen() {
            // Until the person opens or closes the panel, it is open where it docks and closed
            // where it would lie over the page (L55), as the window is now.
            self.agent.update(cx, |a, cx| a.follow_room(!overlays, cx));
        }
        let panel_open = self.agent.read(cx).open;
        // A focused chart paints a floating day card. Move keyboard focus to the
        // panel when it starts covering that chart after a resize.
        if panel_open
            && overlays
            && !self.panel_overlays
            && self.overlay.is_none()
            && self.page.route(cx) == Route::Overview
            && self.page.focus_handle(cx).contains_focused(window, cx)
        {
            window.focus(&self.agent.read(cx).focus_handle(cx), cx);
        }
        self.panel_overlays = panel_open && overlays;
        let overlays = self.panel_overlays;
        if !panel_open {
            self.panel_mode_reported = None;
        }
        // Each opening reports whether the panel docks or lies over the page, and so does a
        // change of window that moves it from one to the other.
        if panel_open && !connecting && self.panel_mode_reported != Some(overlays) {
            self.panel_mode_reported = Some(overlays);
            report::event(
                cx,
                "agent_panel_mode",
                serde_json::json!({"overlay": overlays, "row": f32::from(self.panel_row)}),
            );
        }
        let overlaid = overlays.then(|| self.overlaid_panel(window, cx));
        // The done cards keep to the page's side of a panel lying over it.
        let done_right = if overlaid.is_some() {
            self.agent.read(cx).width_in(window.viewport_size().width)
                + agent_panel::EDGE
                + gpui::rems(1.0).to_pixels(window.rem_size())
        } else {
            gpui::rems(1.0).to_pixels(window.rem_size())
        };
        let dragging = self.agent.read(cx).dragging();
        let nav = crate::kit::page_header::NavState::get(cx);
        let show_nav = !self.page.draws_header(cx) && (nav.back.is_some() || nav.forward.is_some());
        let inert = self.state.read(cx).inert;
        // A result or a refusal, over the top of the page where the person is looking (L81).
        let notice = self.notice.clone().map(|words| {
            div()
                .absolute()
                .top_2()
                .right_4()
                .max_w(gpui::rems(32.0))
                .occlude()
                .shadow_md()
                .child(
                    crate::kit::notice::Notice::info("shell-notice", words).dismissible(|w, cx| {
                        with_shell(w, cx, |s, _, cx| {
                            s.notice = None;
                            cx.notify();
                        })
                    }),
                )
        });
        let session = self.state.read(cx).session.clone();
        // The Connect screen has no page keys: the status line shows none.
        let hints = if connecting {
            &[][..]
        } else {
            self.page.hints(cx)
        };

        let selection = (!connecting)
            .then(|| self.page.selection_total(cx))
            .flatten()
            .filter(|t| !t.read(cx).is_empty());

        let overlay = self.overlay.as_ref().map(|o| {
            // The palette and the key list are dialogs over a dimmed window; the agent's
            // popovers float over the page without dimming it, as on the web.
            let (content, dim) = match o {
                // The kit's question, with its own dimming.
                Overlay::SignInAgain(cancel) => {
                    return crate::kit::dialog::Confirm::new("sign-in-again", SIGN_IN_AGAIN_ASKS)
                        .action("Sign out", true)
                        .cancel_focus(cancel)
                        .on_answer(cx, |this, yes, window, cx| {
                            this.close_overlay(!yes, window, cx);
                            if yes {
                                this.sign_out(window, cx);
                            }
                        })
                        .render(cx);
                }
                Overlay::Palette(p) => (
                    div().w(gpui::px(560.0)).child(p.clone()).into_any_element(),
                    true,
                ),
                Overlay::Keys(k) => (k.clone().into_any_element(), true),
                Overlay::About(a) => (a.clone().into_any_element(), true),
                Overlay::Ask(a) => (a.clone().into_any_element(), false),
                Overlay::Agent(a) => (a.clone().into_any_element(), false),
            };
            let frame = div()
                .id("overlay")
                .absolute()
                .inset_0()
                .flex()
                .justify_center()
                .pt(gpui::px(if dim { 80.0 } else { 56.0 }))
                .when(dim, |d| d.bg(gpui::hsla(0.0, 0.0, 0.0, 0.35)))
                .on_click(cx.listener(|this, _, window, cx| {
                    this.close_overlay(true, window, cx);
                }));
            if dim {
                frame
                    .child(
                        div()
                            .id("overlay-content")
                            .role(Role::Dialog)
                            .aria_label(match o {
                                Overlay::Palette(_) => "Command palette",
                                Overlay::About(_) => "About Purser",
                                _ => "All keys",
                            })
                            .on_click(|_, _, cx| cx.stop_propagation())
                            .child(content),
                    )
                    .into_any_element()
            } else {
                frame
                    .child(
                        div()
                            .id("overlay-content")
                            .occlude()
                            .on_click(|_, _, cx| cx.stop_propagation())
                            .child(content),
                    )
                    .into_any_element()
            }
        });
        let working = agent_cards::working_strip(&self.store, cx);
        let done = agent_cards::done_cards(&self.store, cx);
        let hover_card = self.hover_card.then(|| {
            div()
                .id("agent-hover-card")
                .role(Role::Tooltip)
                .absolute()
                .top(gpui::px(40.0))
                .left(gpui::px(16.0))
                .w(gpui::px(380.0))
                .p_3()
                .rounded_lg()
                .border_1()
                .border_color(hsla(t.border))
                .bg(hsla(t.raised))
                .child(agent_cards::disconnected_body(self.store.read(cx), cx))
        });

        let body = div()
            .id("purser")
            .role(Role::Application)
            .aria_label("Purser")
            .key_context(commands::SHELL)
            .on_action(cx.listener(|this, _: &ShowKeys, w, cx| this.open_keys(w, cx)))
            .on_action(cx.listener(|this, _: &About, w, cx| this.open_about(w, cx)))
            .on_action(cx.listener(|_, _: &Quit, _, cx| cx.quit()))
            .on_action(cx.listener(|this, _: &Dismiss, w, cx| this.dismiss(w, cx)))
            .on_action(cx.listener(|_, _: &FocusNext, window, cx| window.focus_next(cx)))
            .on_action(cx.listener(|_, _: &FocusPrev, window, cx| window.focus_prev(cx)))
            // Signed in: the page, agent and navigation commands.
            .when(!connecting, |d| self.signed_in_actions(d, cx))
            .when(dragging, |d| {
                d.on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _, cx| {
                    this.agent.update(cx, |a, cx| a.on_drag_move(e, cx))
                }))
                .on_mouse_up(
                    gpui::MouseButton::Left,
                    cx.listener(|this, e: &MouseUpEvent, _, cx| {
                        this.agent.update(cx, |a, cx| a.on_drag_end(e, cx))
                    }),
                )
            })
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .bg(hsla(t.surface))
            .text_color(hsla(t.text))
            .when_some(font, |d, f| d.font_family(f))
            .when(chrome == Chrome::HeaderBar, |d| {
                d.child(chrome::header_bar(&title, window, cx))
            })
            .when(connecting, |d| {
                d.child(div().flex_1().min_h_0().child(self.connect.clone()))
            })
            .when(!connecting, |d| {
                d.child(
                    div()
                        .flex()
                        .flex_1()
                        .min_h_0()
                        .relative()
                        .child(self.sidebar.clone())
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .relative()
                                .child(agent_bar::render(
                                    &self.store,
                                    panel_open,
                                    self.page_room(panel_open && !overlays, window, cx),
                                    window,
                                    cx,
                                ))
                                .children(working)
                                // Back and Forward for a page that does not draw the page header yet
                                // (L80), while there is somewhere to go.
                                .when(show_nav, |d| {
                                    d.child(
                                        div()
                                            .px_3()
                                            .pt_1()
                                            .self_start()
                                            .debug_selector(|| "shell-nav".to_string())
                                            .child(crate::kit::page_header::nav_buttons(cx)),
                                    )
                                })
                                // The web's warning above every page of an inert copy (S3).
                                .when(inert, |d| {
                                    d.child(div().px_3().pt_2().child(
                                        crate::kit::notice::Notice::warning(
                                            "inert-copy",
                                            "This copy is inert: no bank syncs and no outbound calls",
                                        ),
                                    ))
                                })
                                // The panel over the page lies below the agent bar, whose Hide
                                // panel stays in reach (L55).
                                .child(
                                    div()
                                        .flex_1()
                                        .min_h_0()
                                        .relative()
                                        .child(self.page.view())
                                        .children(overlaid)
                                        .children(notice),
                                )
                                .when_some(done, |d, cards| {
                                    d.child(
                                        div().absolute().bottom_4().right(done_right).child(cards),
                                    )
                                })
                                .children(hover_card),
                        )
                        .when(panel_open && !overlays, |d| d.child(self.agent.clone())),
                )
            })
            .child(status_line::render(
                status_line::Line {
                    selection,
                    session: &session,
                    feeds: self.state.read(cx).feeds.as_deref(),
                    hints,
                    signed_in: !connecting,
                    agent: &agent_name,
                    presence: &agent_bar::presence_words(self.store.read(cx)),
                },
                window,
                cx,
            ))
            .children(overlay);

        chrome::decorate(body.into_any_element(), window, cx)
    }
}
