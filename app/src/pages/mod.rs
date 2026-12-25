//! Pages: one GPUI view per [`Route`], behind the [`Page`] trait, shown in the shell's page area
//! between the agent bar and the status line.
//!
//! Every beta page is built; each follows the keyboard model (its items are a list: j/k, Enter;
//! the focused item is the agent anchor). The account page ([`account::AccountPage`]) is the
//! account's register (issue #7); [`search::SearchPage`] searches every account (issue #37).
//!
//! # Adding (or building) a page
//!
//! 1. **Route.** Add a variant to [`Route`] (`nav.rs`) with its title and stable kind, and, if
//!    the sidebar lists it, add it to [`Route::SECTIONS`] or the sidebar's list. A page that is
//!    not in the app is not a route (L9).
//! 2. **View.** Create `pages/<name>.rs` with a struct that implements `Render`, `Focusable`
//!    and [`Page`]. Create its focus handle with `cx.focus_handle().tab_stop(true)` (a tracked
//!    handle is in the Tab order only when the handle itself says so; the element's
//!    `.tab_stop(true)` does not reach it). Give its root element `.track_focus(&self.focus)`, `.key_context(...)` (use
//!    [`crate::commands::LIST`] for anything that moves with j/k) and `.on_action(...)` for each
//!    page command it lists in [`Page::commands`]. Read colours with
//!    [`crate::appearance::tokens`], never literals.
//! 3. **Anchor.** Return the focused row, figure or chart day from [`Page::anchor`] (and the
//!    selected rows from [`Page::anchors`]) as an [`Anchor`] of the server's kinds; when an
//!    item is opened, call [`crate::shell::agent_panel::take_pick`] first and ask instead of
//!    opening when pick mode is on. Lists of server rows also implement [`Page::reveal`]
//!    (reference chips), [`Page::entities_changed`] (row glow, `live::glow`) and show the
//!    transaction pins (`AgentStore::pins`).
//! 4. **Open it.** Replace the route's arm in [`open`] with the new view.
//! 5. **Hints.** List the page's most useful keys in [`Page::hints`] for the status line.
//! 6. **Test.** Add in-process walkthroughs (keyboard-only and pointer-only) beside the shell's
//!    in `app/tests/shell.rs`, and the page's screenshots to the desktop suite.

mod access;
pub mod account;
pub mod accounts;
pub mod attention;
mod audit;
pub(crate) mod bank_text_offer;
pub mod bills;
pub mod budgets;
pub mod columns;
pub mod connections;
pub mod editor;
pub mod events;
mod export;
pub mod import;
pub mod investments;
pub mod overview;
pub mod register_row;
pub mod rules;
pub mod search;
pub mod selection;
pub mod selection_total;
mod server_security;
pub mod settings;
mod setup;
pub mod spending;
pub mod split_card;
pub mod sync_now;

use crate::commands::CommandId;
use crate::nav::Route;
use crate::shell::agent_panel::Anchor;
use crate::shell::state::AppState;
use gpui::{
    AnyView, App, AppContext as _, Context, Entity, FocusHandle, Focusable, Render, Window,
};

/// A page's view as the person left it (filters, scroll position, selected row), which Back and
/// Forward hand back to a page opened again from its route (DESIGN.md §17.4, L80). Each page
/// keeps what it needs in a type of its own: `ViewState::new(MyView { … })`, then
/// `view.take::<MyView>()` in [`Page::restore_view`].
pub struct ViewState(Box<dyn std::any::Any>);

impl ViewState {
    pub fn new<T: 'static>(view: T) -> Self {
        ViewState(Box::new(view))
    }

    /// The page's own view, if `T` is what it saved.
    pub fn take<T: 'static>(self) -> Option<T> {
        self.0.downcast().ok().map(|b| *b)
    }
}

/// What the shell needs from every page.
pub trait Page: Render + Focusable {
    fn route(&self) -> Route;

    /// The view to restore when the person comes back with Back or Forward to a page the shell
    /// no longer holds (one step back keeps the page itself, so it needs nothing). What the
    /// route already carries (a Transactions filter, a Settings section) is not repeated here.
    /// The default saves nothing: the page opens as new.
    ///
    /// Pages that do not save their view yet (the account page and register, Needs attention,
    /// Bills & income, Spending, Investments, Budgets, Settings): their area workers implement
    /// these two methods with their filters, scroll offset and focused row.
    fn save_view(&self, _window: &Window, _cx: &App) -> Option<ViewState> {
        None
    }

    /// Show `view`, saved by [`Page::save_view`] on a page of the same route. A page still
    /// loading keeps it and applies it once its rows are there.
    fn restore_view(&mut self, _view: ViewState, _window: &mut Window, _cx: &mut Context<Self>)
    where
        Self: Sized,
    {
    }

    /// The page draws its own header with `kit::page_header` (Back and Forward included). The
    /// shell draws Back and Forward above a page that does not, while it has somewhere to go.
    fn draws_header(&self) -> bool {
        false
    }

    /// The views drawn inside this page that hold live reads of their own: out of sight with it.
    fn parts(&self) -> Vec<gpui::EntityId> {
        vec![]
    }

    /// The page commands (group "This page") the page handles; the palette lists only these.
    fn commands(&self) -> &'static [CommandId] {
        &[]
    }

    /// The name of `n` here: "Add transaction", "New scheduled transaction".
    fn add_label(&self) -> Option<&'static str> {
        None
    }

    /// Run a page command the shell received while the focus was outside the page (Search,
    /// Add, Sync now); false when the page does not take it.
    fn run_command(&mut self, _id: CommandId, _window: &mut Window, _cx: &mut Context<Self>) -> bool
    where
        Self: Sized,
    {
        false
    }

    /// Keys the status line hints at while this page is shown (after the app-wide ones).
    fn hints(&self) -> &'static [CommandId] {
        &[CommandId::SelectNext, CommandId::OpenItem]
    }

    /// The page's selected rows, counted and totalled, for the status line; a page that says it
    /// in its own selection bar has none here.
    fn selection_total(&self) -> Option<Entity<selection_total::SelectionTotal>> {
        None
    }

    /// The focused item, the anchor for Ask and Have it change (L5); `None` means pick mode.
    fn anchor(&self, window: &Window, cx: &App) -> Option<Anchor>;

    /// Every anchor for Ask and Have it change: the selected rows (Shift+j/k, Shift-click, up to
    /// 20), else the focused item. Empty means pick mode.
    fn anchors(&self, window: &Window, cx: &App) -> Vec<Anchor> {
        self.anchor(window, cx).into_iter().collect()
    }

    /// Show an answer's reference on this page (select its row). False when the page has no
    /// such item; a page still loading may keep it and select it once loaded (and say true).
    fn reveal(
        &mut self,
        _kind: &str,
        _id: &str,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> bool
    where
        Self: Sized,
    {
        false
    }

    /// Open transaction `id` in this page's list, selected, wherever it is in the list (a
    /// search result opens its account's register this way). False when the page has no list
    /// of transactions.
    fn open_transaction(&mut self, _id: &str, _window: &mut Window, _cx: &mut Context<Self>) -> bool
    where
        Self: Sized,
    {
        false
    }

    /// Entities changed on the server (an agent's change request named them): rows showing
    /// them re-read and glow (`live::glow`). `agent` is the agent's name when a claimed
    /// request changed them.
    fn entities_changed(
        &mut self,
        _entities: &[(String, String)],
        _agent: Option<&str>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) where
        Self: Sized,
    {
    }
}

/// A page as the shell holds it, whatever its type.
pub trait PageHandle {
    fn route(&self, cx: &App) -> Route;
    fn save_view(&self, window: &Window, cx: &App) -> Option<ViewState>;
    fn restore_view(&self, view: ViewState, window: &mut Window, cx: &mut App);
    fn draws_header(&self, cx: &App) -> bool;
    fn view(&self) -> AnyView;
    /// Out of sight, kept for Back or Forward (or shown again): its live reads wait meanwhile.
    fn set_hidden(&self, hidden: bool, cx: &App);
    fn focus_handle(&self, cx: &App) -> FocusHandle;
    fn commands(&self, cx: &App) -> &'static [CommandId];
    fn add_label(&self, cx: &App) -> Option<&'static str>;
    fn hints(&self, cx: &App) -> &'static [CommandId];
    fn selection_total(&self, cx: &App) -> Option<Entity<selection_total::SelectionTotal>>;
    fn anchor(&self, window: &Window, cx: &App) -> Option<Anchor>;
    fn anchors(&self, window: &Window, cx: &App) -> Vec<Anchor>;
    fn reveal(&self, kind: &str, id: &str, window: &mut Window, cx: &mut App) -> bool;
    fn run_command(&self, id: CommandId, window: &mut Window, cx: &mut App) -> bool;
    fn open_transaction(&self, id: &str, window: &mut Window, cx: &mut App) -> bool;
    fn entities_changed(
        &self,
        entities: &[(String, String)],
        agent: Option<&str>,
        window: &mut Window,
        cx: &mut App,
    );
}

impl<T: Page + 'static> PageHandle for Entity<T> {
    fn route(&self, cx: &App) -> Route {
        self.read(cx).route()
    }
    fn save_view(&self, window: &Window, cx: &App) -> Option<ViewState> {
        self.read(cx).save_view(window, cx)
    }
    fn restore_view(&self, view: ViewState, window: &mut Window, cx: &mut App) {
        self.update(cx, |p, cx| p.restore_view(view, window, cx))
    }
    fn draws_header(&self, cx: &App) -> bool {
        self.read(cx).draws_header()
    }
    fn view(&self) -> AnyView {
        self.clone().into()
    }
    fn set_hidden(&self, hidden: bool, cx: &App) {
        crate::live::set_hidden(self.entity_id(), hidden, cx);
        for part in self.read(cx).parts() {
            crate::live::set_hidden(part, hidden, cx);
        }
    }
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.read(cx).focus_handle(cx)
    }
    fn commands(&self, cx: &App) -> &'static [CommandId] {
        self.read(cx).commands()
    }
    fn add_label(&self, cx: &App) -> Option<&'static str> {
        self.read(cx).add_label()
    }
    fn hints(&self, cx: &App) -> &'static [CommandId] {
        self.read(cx).hints()
    }
    fn selection_total(&self, cx: &App) -> Option<Entity<selection_total::SelectionTotal>> {
        self.read(cx).selection_total()
    }
    fn anchor(&self, window: &Window, cx: &App) -> Option<Anchor> {
        self.read(cx).anchor(window, cx)
    }
    fn anchors(&self, window: &Window, cx: &App) -> Vec<Anchor> {
        self.read(cx).anchors(window, cx)
    }
    fn reveal(&self, kind: &str, id: &str, window: &mut Window, cx: &mut App) -> bool {
        self.update(cx, |p, cx| p.reveal(kind, id, window, cx))
    }
    fn run_command(&self, id: CommandId, window: &mut Window, cx: &mut App) -> bool {
        self.update(cx, |p, cx| p.run_command(id, window, cx))
    }
    fn open_transaction(&self, id: &str, window: &mut Window, cx: &mut App) -> bool {
        self.update(cx, |p, cx| p.open_transaction(id, window, cx))
    }
    fn entities_changed(
        &self,
        entities: &[(String, String)],
        agent: Option<&str>,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.update(cx, |p, cx| p.entities_changed(entities, agent, window, cx))
    }
}

/// Build the view for `route`. Every Settings route opens in the Settings layout
/// ([`settings::SettingsPage`]), which builds its section's page with [`open_page`].
pub fn open(
    route: &Route,
    state: &Entity<AppState>,
    window: &mut Window,
    cx: &mut App,
) -> Box<dyn PageHandle> {
    if let Route::Settings { section } = route {
        return Box::new(
            cx.new(|cx| settings::SettingsPage::new(state.clone(), section.clone(), window, cx)),
        );
    }
    open_page(route, state, window, cx)
}

/// Build the page itself for `route` (a Settings section without the layout around it).
pub fn open_page(
    route: &Route,
    state: &Entity<AppState>,
    window: &mut Window,
    cx: &mut App,
) -> Box<dyn PageHandle> {
    match route {
        Route::Budgets => {
            Box::new(cx.new(|cx| budgets::BudgetsPage::new(state.clone(), window, cx)))
        }
        Route::Settings { section } if section == "general" => {
            Box::new(cx.new(|cx| connections::general::GeneralPage::new(state.clone(), window, cx)))
        }
        Route::Settings { section } if section == "market-data" => Box::new(
            cx.new(|cx| connections::market::MarketDataPage::new(state.clone(), window, cx)),
        ),
        Route::Settings { section } if section == "connections" => {
            Box::new(cx.new(|cx| connections::ConnectionsPage::new(state.clone(), window, cx)))
        }
        Route::Import => Box::new(cx.new(|cx| import::ImportPage::new(state.clone(), window, cx))),
        Route::Settings { section }
            if section == "categories"
                || section == "categories/ai"
                || section == "rules"
                || section.starts_with("rules/") =>
        {
            Box::new(cx.new(|cx| rules::RulesPage::new(state.clone(), section.clone(), window, cx)))
        }
        Route::Settings { section }
            if matches!(
                section.as_str(),
                "agents/events" | "agents/ask-before" | "agents/ui-integration"
            ) =>
        {
            Box::new(
                cx.new(|cx| events::EventsPage::new(state.clone(), section.clone(), window, cx)),
            )
        }
        Route::Settings { section } if section == "security/server" => Box::new(
            cx.new(|cx| server_security::ServerSecurityPage::new(state.clone(), window, cx)),
        ),
        Route::Settings { section } if section == "setup" => {
            Box::new(cx.new(|cx| setup::SetupPage::new(state.clone(), window, cx)))
        }
        Route::Settings { section } if section == "audit" || section.starts_with("audit/") => {
            Box::new(cx.new(|cx| audit::AuditPage::new(state.clone(), section.clone(), window, cx)))
        }
        Route::Settings { section }
            if matches!(
                section.as_str(),
                "users" | "security" | "agents" | "agents/devices"
            ) =>
        {
            Box::new(
                cx.new(|cx| access::AccessPage::new(state.clone(), section.clone(), window, cx)),
            )
        }
        // Settings itself: the layout's overview (no section has no page of its own).
        Route::Settings { .. } => Box::new(
            cx.new(|cx| settings::SettingsPage::new(state.clone(), String::new(), window, cx)),
        ),
        Route::Spending => {
            Box::new(cx.new(|cx| spending::SpendingPage::new(state.clone(), window, cx)))
        }
        Route::AccountHoldings { .. } | Route::Investments | Route::Holding { .. } => {
            Box::new(cx.new(|cx| {
                investments::InvestmentsPage::new(state.clone(), route.clone(), window, cx)
            }))
        }
        Route::Overview => {
            Box::new(cx.new(|cx| overview::OverviewPage::new(state.clone(), window, cx)))
        }
        Route::NeedsAttention { type_key } => {
            Box::new(cx.new(|cx| {
                attention::AttentionPage::new(state.clone(), type_key.clone(), window, cx)
            }))
        }
        Route::AccountReview { id, name } => Box::new(cx.new(|cx| {
            let route = Route::Account {
                id: id.clone(),
                name: name.clone(),
            };
            let mut page = account::AccountPage::new(route, state.clone(), window, cx);
            page.show_needing_review(cx);
            page
        })),
        Route::Account { .. } => Box::new(
            cx.new(|cx| account::AccountPage::new(route.clone(), state.clone(), window, cx)),
        ),
        Route::Accounts => Box::new(cx.new(|cx| accounts::AccountsPage::new(state.clone(), cx))),
        Route::BillsAndIncome => {
            Box::new(cx.new(|cx| bills::BillsPage::new(state.clone(), window, cx)))
        }
        Route::EditSchedule { id } => {
            Box::new(cx.new(|cx| bills::BillsPage::editing(state.clone(), id.clone(), window, cx)))
        }
        Route::Selection { ids, note } => Box::new(cx.new(|cx| {
            selection::SelectionPage::new(state.clone(), ids.clone(), note.clone(), window, cx)
        })),
        Route::Transactions { query } => Box::new(
            cx.new(|cx| search::SearchPage::transactions(query, state.clone(), window, cx)),
        ),
        Route::Search { query } => {
            Box::new(cx.new(|cx| search::SearchPage::new(query.clone(), state.clone(), window, cx)))
        }
    }
}
