//! What every account page shares (issue #33), so that opening an account reads only what is
//! its own:
//!
//! - **The lists every row needs** ([`List`]): the ledger's today, the categories and the
//!   accounts by path (names), the connections (Sync now), whether AI categorization is set up
//!   and the proposed matches. They are read once for the app and kept current: signed in, each
//!   is a [`reads::watch`] (a `/live` subscription, polled where the socket refuses it); on
//!   synthetic data each is read once, and again after a write ([`Shared::refresh`]).
//! - **The last few accounts' registers** ([`KEEP_ACCOUNTS`]): a page that closes keeps its
//!   window's first pages here ([`Paged::kept`]), in memory only, and the account's next visit
//!   shows them at once and reads its first page again. Signing out, or into another server,
//!   forgets them.

use super::send;
use crate::accounts::ApiConnection;
use crate::net::NetError;
use crate::reads::{self, Body, Watch};
use crate::register::Backend;
use crate::register::window::Paged;
use crate::register::wire::{self, Named, ProposedMatch};
use crate::shell::state::AppState;
use gpui::{App, AppContext as _, Context, Entity, Global};
use serde_json::Value;
use std::collections::VecDeque;
use std::rc::Rc;
use std::sync::Arc;

/// Registers kept between visits, the most recently closed first to stay.
pub(crate) const KEEP_ACCOUNTS: usize = 5;

/// One of the lists every account page uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum List {
    Clock,
    Categories,
    Accounts,
    Connections,
    Categorize,
    Proposed,
}

impl List {
    const ALL: [List; 6] = [
        List::Clock,
        List::Categories,
        List::Accounts,
        List::Connections,
        List::Categorize,
        List::Proposed,
    ];

    /// The GET path, exactly as it is watched and refreshed.
    pub(crate) fn path(self) -> &'static str {
        match self {
            List::Clock => "/clock",
            List::Categories => "/categories",
            List::Accounts => "/accounts?include_balances=true&include_hidden=true",
            List::Connections => "/connections",
            List::Categorize => "/categorize/status",
            List::Proposed => "/matching/proposed",
        }
    }
}

#[derive(Default)]
pub(crate) struct Shared {
    /// The backend the lists and registers were read through; another one starts afresh.
    backend: Option<Backend>,
    /// Bumped whenever the backend changes, so a late answer for the old one is dropped.
    epoch: u64,
    pub(crate) today: Option<String>,
    pub(crate) categories: Vec<Named>,
    pub(crate) accounts: Vec<Named>,
    /// None until the first answer.
    pub(crate) connections: Option<Vec<ApiConnection>>,
    pub(crate) proposed: Vec<ProposedMatch>,
    pub(crate) ai_configured: bool,
    watches: Vec<Watch>,
    /// Account id → its kept register, the most recently closed last.
    kept: VecDeque<(String, Paged)>,
}

struct SharedGlobal(Entity<Shared>);
impl Global for SharedGlobal {}

/// The app's one [`Shared`], made on first use.
pub(crate) fn shared(state: &Entity<AppState>, cx: &mut App) -> Entity<Shared> {
    if let Some(g) = cx.try_global::<SharedGlobal>() {
        return g.0.clone();
    }
    let state = state.clone();
    let entity = cx.new(|cx: &mut Context<Shared>| {
        cx.observe(&state, |this, state, cx| this.session_changed(&state, cx))
            .detach();
        // The live client replaced the read source (sign-in, a refused socket): watch again.
        cx.observe_global::<reads::Reads>(|this, cx| this.rewatch(cx))
            .detach();
        Shared::default()
    });
    cx.set_global(SharedGlobal(entity.clone()));
    entity
}

fn same(a: &Backend, b: &Backend) -> bool {
    match (a, b) {
        (Backend::Server(a), Backend::Server(b)) => Arc::ptr_eq(a, b),
        (Backend::Synthetic(a), Backend::Synthetic(b)) => Arc::ptr_eq(a, b),
        _ => false,
    }
}

impl Shared {
    /// Read the lists through `backend` (an account page's), unless they already are.
    pub(crate) fn start(&mut self, backend: &Backend, cx: &mut Context<Self>) {
        if self.backend.as_ref().is_some_and(|b| same(b, backend)) {
            return;
        }
        self.forget();
        self.backend = Some(backend.clone());
        if backend.is_synthetic() {
            for list in List::ALL {
                self.read(list, cx);
            }
        } else {
            self.rewatch(cx);
        }
    }

    /// Forget every list and register (another server, or signed out).
    fn forget(&mut self) {
        let epoch = self.epoch + 1;
        *self = Shared {
            epoch,
            ..Shared::default()
        };
    }

    /// Signed out, or signed in again with another grant: what was read is not the person's
    /// any more.
    fn session_changed(&mut self, state: &Entity<AppState>, cx: &mut Context<Self>) {
        let Some(Backend::Server(grant)) = &self.backend else {
            return;
        };
        let same_grant = state
            .read(cx)
            .api
            .as_ref()
            .is_some_and(|g| Arc::ptr_eq(g, grant));
        if !same_grant {
            self.forget();
            cx.notify();
        }
    }

    /// Watch every list through the installed read source (signed in only).
    fn rewatch(&mut self, cx: &mut Context<Self>) {
        if !matches!(self.backend, Some(Backend::Server(_))) {
            return;
        }
        self.watches.clear();
        for list in List::ALL {
            let this = cx.entity().downgrade();
            let on_body: reads::OnBody = Rc::new(move |body, cx: &mut App| {
                this.update(cx, |s, cx| s.apply(list, body, cx)).ok();
            });
            match reads::watch(list.path(), on_body, cx) {
                Some(w) => self.watches.push(w),
                // No source yet: read it once; the source's arrival watches it.
                None => self.read(list, cx),
            }
        }
    }

    /// One read of `list` through the backend.
    fn read(&mut self, list: List, cx: &mut Context<Self>) {
        let Some(b) = self.backend.clone() else {
            return;
        };
        let epoch = self.epoch;
        send(
            b,
            "GET",
            list.path().into(),
            None,
            cx,
            move |this, r, cx| {
                if this.epoch == epoch {
                    this.apply(list, r.map_err(|f| NetError::Other(f.words)), cx);
                }
            },
        );
    }

    /// A list's body. A failed read keeps what was read before.
    fn apply(&mut self, list: List, body: Body, cx: &mut Context<Self>) {
        let Ok(v) = body else {
            return;
        };
        match list {
            List::Clock => {
                if let Some(t) = v.get("ledger_today").and_then(Value::as_str) {
                    self.today = Some(t.to_string());
                }
            }
            List::Categories => self.categories = wire::list(&v),
            List::Accounts => self.accounts = wire::list(&v),
            List::Connections => self.connections = Some(wire::list(&v)),
            List::Categorize => {
                self.ai_configured = v
                    .get("configured")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
            }
            List::Proposed => self.proposed = wire::list(&v),
        }
        cx.notify();
    }

    /// Read `list` again now (after the person's own write, which the socket also brings).
    pub(crate) fn refresh(&mut self, list: List, cx: &mut Context<Self>) {
        if self.watches.is_empty() {
            self.read(list, cx);
        } else {
            reads::refresh(list.path(), cx);
        }
    }

    /// Keep a closing page's register for its account's next visit (read through `backend`).
    pub(crate) fn keep(&mut self, backend: &Backend, account_id: String, paged: Paged) {
        if !self.backend.as_ref().is_some_and(|b| same(b, backend)) {
            return;
        }
        self.kept.retain(|(id, _)| *id != account_id);
        self.kept.push_back((account_id, paged));
        while self.kept.len() > KEEP_ACCOUNTS {
            self.kept.pop_front();
        }
    }

    /// The account's kept register, if it has one (it is the opening page's from now on).
    pub(crate) fn take(&mut self, account_id: &str) -> Option<Paged> {
        let at = self.kept.iter().position(|(id, _)| id == account_id)?;
        self.kept.remove(at).map(|(_, p)| p)
    }
}

/// The accounts whose registers are kept, the most recently closed last (tests).
pub(crate) fn kept_accounts(cx: &App) -> Vec<String> {
    cx.try_global::<SharedGlobal>()
        .map(|g| g.0.read(cx).kept.iter().map(|(id, _)| id.clone()).collect())
        .unwrap_or_default()
}
