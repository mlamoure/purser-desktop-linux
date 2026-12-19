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

pub mod account;
pub mod accounts;
pub mod attention;
pub mod bills;
pub mod columns;
pub mod editor;
pub mod overview;
pub mod register_row;
pub mod search;
pub mod split_card;
pub mod sync_now;

use crate::commands::CommandId;
use crate::nav::Route;
use crate::shell::agent_panel::Anchor;
use crate::shell::state::AppState;
use gpui::{
    AnyView, App, AppContext as _, Context, Entity, FocusHandle, Focusable, Render, Window,
};

/// What the shell needs from every page.
pub trait Page: Render + Focusable {
    fn route(&self) -> Route;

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
    fn view(&self) -> AnyView;
    fn focus_handle(&self, cx: &App) -> FocusHandle;
    fn commands(&self, cx: &App) -> &'static [CommandId];
    fn add_label(&self, cx: &App) -> Option<&'static str>;
    fn hints(&self, cx: &App) -> &'static [CommandId];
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
    fn view(&self) -> AnyView {
        self.clone().into()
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

/// Build the view for `route`.
pub fn open(
    route: &Route,
    state: &Entity<AppState>,
    window: &mut Window,
    cx: &mut App,
) -> Box<dyn PageHandle> {
    match route {
        Route::Overview => {
            Box::new(cx.new(|cx| overview::OverviewPage::new(state.clone(), window, cx)))
        }
        Route::NeedsAttention { type_key } => {
            Box::new(cx.new(|cx| {
                attention::AttentionPage::new(state.clone(), type_key.clone(), window, cx)
            }))
        }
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
        Route::Search { query } => {
            Box::new(cx.new(|cx| search::SearchPage::new(query.clone(), state.clone(), window, cx)))
        }
    }
}
