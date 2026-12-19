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

pub mod agent_bar;
pub mod agent_cards;
pub mod agent_panel;
pub mod agent_view;
pub mod ask;
pub mod chrome;
pub mod connect_screen;
pub mod keys_help;
pub mod palette;
pub mod sidebar;
pub mod state;
pub mod status_line;

use crate::agent::api::Mode;
use crate::agent::store::{AgentStore, StoreEvent, StoreGlobal};
use crate::appearance::{self, Appearance, hsla, tokens};
use crate::commands::{
    self, AddItem, Ask, AskAboutPage, CommandId, CopyLogs, Dismiss, FocusNext, FocusPrev,
    GoToAccounts, GoToBillsAndIncome, GoToNeedsAttention, GoToOverview, HaveChange, OpenPalette,
    Search, SearchEveryAccount, ShowKeys, SignOut, SyncNow, ToggleAgentPanel, ToggleChart,
};
use crate::config::{Config, StartPage};
use crate::nav::Route;
use crate::pages::{self, PageHandle};
use crate::report;
use agent_cards::{AgentPopover, CardEvent, PopoverKind};
use agent_panel::{AgentPanel, Anchor, AskKind};
use ask::{AskEvent, AskPopover};
use chrome::Chrome;
use connect_screen::ConnectScreen;
use gpui::{
    AnimationExt as _, App, AppContext as _, ClipboardItem, Context, Entity, FocusHandle, Global,
    IntoElement, MouseMoveEvent, MouseUpEvent, Render, Role, WeakEntity, Window, WindowAppearance,
    div, prelude::*,
};
use keys_help::{KeysHelp, KeysHelpEvent};
use palette::{Entries, Palette, PaletteEntry, PaletteEvent};
use sidebar::{Sidebar, SidebarEvent};
use state::AppState;

/// The overlay on top of the window, if any.
enum Overlay {
    Palette(Entity<Palette>),
    Keys(Entity<KeysHelp>),
    /// The Ask popover.
    Ask(Entity<AskPopover>),
    /// The agent group's popovers: the queue, the connect steps, the disconnected card.
    Agent(Entity<AgentPopover>),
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
    overlay: Option<Overlay>,
    /// Where the focus goes back to when an overlay closes.
    return_focus: Option<FocusHandle>,
    /// An account named by `PURSER_START`, opened once the accounts are known.
    pending_start: Option<String>,
    chrome: Option<(Chrome, f32)>,
    /// A short message in the status line (e.g. "Logs copied"), and the count that lets only the
    /// newest one clear itself.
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
            },
        )
        .detach();
        cx.observe_in(&state, window, |this, _, window, cx| {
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

    fn go(&mut self, route: Route, window: &mut Window, cx: &mut Context<Self>) {
        self.close_overlay(false, window, cx);
        if self.page.route(cx) != route {
            self.page = pages::open(&route, &self.state, window, cx);
            report::event(
                cx,
                "page_shown",
                serde_json::json!({"route": route.kind(), "title": route.title()}),
            );
        }
        self.sidebar.update(cx, |s, cx| s.set_current(route, cx));
        window.focus(&self.page.focus_handle(cx), cx);
        cx.notify();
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
        // An account page whose account is gone (signed out) goes back to Overview.
        if let Route::Account { id, .. } = self.page.route(cx)
            && session.account(&id).is_none()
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
            |this, _, ev: &AskEvent, window, cx| match ev {
                AskEvent::Close => {
                    this.close_overlay(true, window, cx);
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
            "transaction" => {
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
        let entries = Entries::build(
            &self.agent_name(cx),
            self.page.commands(cx),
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
            cx.notify();
            return;
        }
        if self.panel_overlays && self.agent.read(cx).open {
            self.toggle_panel(window, cx);
        }
    }

    /// Whether the open agent panel overlays the page (L55): docked, it would leave a register
    /// narrower than its narrowest complete row, the compact one L52 allows (with the cleared
    /// mark), in the UI font. One width for every page, so the panel keeps its mode from page to
    /// page. The room is the
    /// window's less the sidebar's; neither depends on the panel's mode, so the mode does not
    /// flip back and forth as the panel changes it.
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
            .on_action(cx.listener(|this, _: &OpenPalette, w, cx| this.open_palette(w, cx)))
            .on_action(cx.listener(|this, _: &CopyLogs, _, cx| this.copy_logs(cx)))
            .on_action(cx.listener(|this, _: &SignOut, w, cx| this.sign_out(w, cx)))
    }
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
        let session = self.state.read(cx).session.clone();
        // The Connect screen has no page keys: the status line shows none.
        let hints = if connecting {
            &[][..]
        } else {
            self.page.hints(cx)
        };

        let overlay = self.overlay.as_ref().map(|o| {
            // The palette and the key list are dialogs over a dimmed window; the agent's
            // popovers float over the page without dimming it, as on the web.
            let (content, dim) = match o {
                Overlay::Palette(p) => (
                    div().w(gpui::px(560.0)).child(p.clone()).into_any_element(),
                    true,
                ),
                Overlay::Keys(k) => (k.clone().into_any_element(), true),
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
                frame.child(
                    div()
                        .id("overlay-content")
                        .role(Role::Dialog)
                        .aria_label(match o {
                            Overlay::Palette(_) => "Command palette",
                            _ => "All keys",
                        })
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .child(content),
                )
            } else {
                frame.child(
                    div()
                        .id("overlay-content")
                        .occlude()
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .child(content),
                )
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
                                .child(agent_bar::render(&self.store, panel_open, window, cx))
                                .children(working)
                                // The panel over the page lies below the agent bar, whose Hide
                                // panel stays in reach (L55).
                                .child(
                                    div()
                                        .flex_1()
                                        .min_h_0()
                                        .relative()
                                        .child(self.page.view())
                                        .children(overlaid),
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
                &session,
                hints,
                !connecting,
                &agent_name,
                &agent_bar::presence_words(self.store.read(cx)),
                self.notice.as_deref(),
                cx,
            ))
            .children(overlay);

        chrome::decorate(body.into_any_element(), window, cx)
    }
}
