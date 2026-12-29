//! The Accounts list, including native account and asset creation.
//!
//! The page reads `GET /accounts` with balances (and hidden or closed accounts when asked),
//! groups the rows as the sidebar does with exact decimal subtotals and Investments'
//! sub-groups ([`crate::accounts`]), and subscribes to the same read on the `/live` socket so
//! balances change in place and glow. Sync now appears when a connection that is not removed
//! exists. The list is the kit's table (`kit::table`, DESIGN.md §17.4) with the web's columns
//! (`components/AccountsTable.tsx`): Account (the type's icon names the type on hover, the
//! hidden and closed badges, the ledger path), Synced through (the feed's provider, or
//! "Entered by hand"), Last synced (for a connected account), Balance.
//!
//! Keys: j/k (arrows, Home/End, Page Up/Down) move over the group headers, sub-group headings
//! and accounts; Enter opens an account or folds a group; `a`/`c` ask about the focused account
//! or subtotal; Show hidden and Show closed are checkboxes (Tab, Space). Every one is also a
//! click.

use crate::accounts::{
    self, AccountIcon, AccountRow, ApiConnection, Glows, Group, Item, NO_ACCOUNTS,
};
use crate::appearance::{hsla, tokens};
use crate::commands::{
    CommandId, OpenItem, SelectFirst, SelectLast, SelectNext, SelectPageDown, SelectPageUp,
    SelectPrev, SyncNow,
};
use crate::kit::page_header::PageHeader;
use crate::kit::table::{self, Column, Row, Table};
use crate::kit::values;
use crate::live::{self, LiveEvent};
use crate::model::ApiAccount;
use crate::nav::Route;
use crate::net::NetError;
use crate::pages::Page;
use crate::pages::account::options::{Finished, Options, Task as AccountTask};
use crate::pages::columns::{Sample, Text};
use crate::pages::sync_now::{self, SyncNow as SyncControl};
use crate::report;
use crate::shell;
use crate::shell::agent_panel::{self, Anchor};
use crate::shell::state::AppState;
use crate::ui;
use crate::ui::PressExt as _;
use gpui::{
    App, Context, Entity, FocusHandle, Focusable, IntoElement, Render, Role, ScrollHandle,
    SharedString, Window, div, prelude::*, px, rems,
};
use gpui_component::Icon;
use gpui_component::Sizable as _;
use gpui_component::checkbox::Checkbox;
use gpui_kit_assets::IconName;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::Instant;

/// How many items Page Up and Page Down move.
const PAGE_STEP: usize = 10;

enum Load {
    /// Not signed in.
    Waiting,
    Loading,
    Loaded,
    Failed(String),
}

/// Where an account's transactions come from (the web's Synced through and Last synced).
#[derive(Clone, Debug, Default, serde::Deserialize)]
struct Feed {
    #[serde(default)]
    feed_provider: Option<String>,
    #[serde(default)]
    connection_id: Option<String>,
}

/// The web's Synced through (the feed's provider, or "Entered by hand") and, for an account a
/// connection fills, Last synced ("Today 6:02 AM · 5 minutes ago", or "Not synced yet"); no
/// Last synced until the connections are read.
fn synced_words(feed: &Feed, connections: &[ApiConnection], now: i64) -> (String, Option<String>) {
    let through = feed
        .feed_provider
        .as_deref()
        .map(accounts::provider_name)
        .unwrap_or_else(|| "Entered by hand".into());
    let last = feed.connection_id.as_deref().and_then(|id| {
        let c = connections.iter().find(|c| c.id == id)?;
        Some(match c.last_fetch_at.as_deref() {
            Some(ts) => values::timestamp_ago(ts, now),
            None => "Not synced yet".into(),
        })
    });
    (through, last)
}

/// `GET /accounts` items as the list's rows and their feeds, by account id.
fn read_rows(
    items: Vec<serde_json::Value>,
) -> Result<(Vec<AccountRow>, HashMap<String, Feed>), NetError> {
    let mut rows = Vec::with_capacity(items.len());
    let mut feeds = HashMap::new();
    for item in items {
        let feed: Feed = serde_json::from_value(item.clone()).unwrap_or_default();
        let a: ApiAccount = serde_json::from_value(item)
            .map_err(|e| NetError::Other(format!("GET /accounts: {e}")))?;
        feeds.insert(a.id.clone(), feed);
        rows.push(AccountRow::from(a));
    }
    Ok((rows, feeds))
}

pub struct AccountsPage {
    options: Option<Entity<Options>>,
    feeds: HashMap<String, Feed>,
    state: Entity<AppState>,
    focus: FocusHandle,
    scroll: ScrollHandle,
    show_hidden: bool,
    show_closed: bool,
    rows: Vec<AccountRow>,
    groups: Vec<Group>,
    items: Vec<Item>,
    collapsed: HashSet<String>,
    /// Where the folds are remembered (`None` in the in-process tests: they last for the run).
    collapsed_dir: Option<std::path::PathBuf>,
    selected: usize,
    load: Load,
    /// Bumped by every read; an older read's answer is dropped.
    attempt: u64,
    sync: SyncControl,
    /// The page's read on the live socket, for the query it shows.
    live: Option<live::Subscription>,
    glows: Glows,
    glow_timer: Option<gpui::Task<()>>,
}

impl AccountsPage {
    /// Add account or Add asset in the side sheet over the list (L90); a new asset opens.
    pub(crate) fn open_create(
        &mut self,
        task: AccountTask,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let s = self.state.read(cx);
        let Some(b) = crate::pages::account::backend(
            s.config.synthetic,
            s.config.synthetic_rows,
            s.api.clone(),
            cx,
        ) else {
            return;
        };
        let page = cx.new(|cx| {
            Options::new(
                b,
                String::new(),
                task,
                serde_json::Value::Null,
                false,
                window,
                cx,
            )
        });
        cx.subscribe_in(&page, window, move |this, sheet, f: &Finished, w, cx| {
            let focus = this.focus.clone();
            sheet.update(cx, |s, cx| s.give_focus_back(&focus, w, cx));
            this.options = None;
            this.reload(cx);
            // Add asset opens the new asset, as the web does.
            if task == AccountTask::Asset
                && let Some((id, name)) = f.created.clone()
            {
                crate::shell::navigate(crate::nav::Route::Account { id, name }, w, cx);
            }
            cx.notify();
        })
        .detach();
        self.options = Some(page);
        cx.notify();
    }

    pub fn new(state: Entity<AppState>, cx: &mut Context<Self>) -> Self {
        let collapsed_dir = state.read(cx).config.config_dir.clone();
        let collapsed = collapsed_dir
            .as_deref()
            .map(accounts::load_collapsed)
            .unwrap_or_default();
        cx.observe(&state, |this, state, cx| {
            let signed_in = state.read(cx).api.is_some() || state.read(cx).config.synthetic;
            match (&this.load, signed_in) {
                (Load::Waiting, true) => this.reload(cx),
                (Load::Waiting, false) => {}
                (_, false) => this.signed_out(cx),
                _ => {}
            }
        })
        .detach();
        cx.subscribe(&live::hub(cx), |this, _, ev: &LiveEvent, cx| {
            this.on_live(ev, cx)
        })
        .detach();
        let mut this = AccountsPage {
            options: None,
            feeds: HashMap::new(),
            state,
            focus: cx.focus_handle().tab_stop(true),
            scroll: ScrollHandle::new(),
            show_hidden: false,
            show_closed: false,
            rows: Vec::new(),
            groups: Vec::new(),
            items: Vec::new(),
            collapsed,
            collapsed_dir,
            selected: 0,
            load: Load::Waiting,
            attempt: 0,
            sync: SyncControl::default(),
            live: None,
            glows: Glows::default(),
            glow_timer: None,
        };
        this.reload(cx);
        this
    }

    // ---- reading --------------------------------------------------------------------------------

    /// Read the accounts (and the connections, for Sync now) for the current toggles, and
    /// subscribe to the same read on the live socket.
    fn reload(&mut self, cx: &mut Context<Self>) {
        let state = self.state.read(cx);
        if state.config.synthetic {
            let (h, c) = (self.show_hidden, self.show_closed);
            let rows = crate::model::synthetic_api_accounts()
                .into_iter()
                .filter(|a| (h || a.hidden_at.is_none()) && (c || a.closed_at.is_none()))
                .map(AccountRow::from)
                .collect();
            self.sync.set_connections(sync_now::synthetic_connections());
            self.set_rows(rows, false, cx);
            self.load = Load::Loaded;
            self.report_loaded("synthetic", cx);
            cx.notify();
            return;
        }
        let Some(api) = state.api.clone() else {
            self.signed_out(cx);
            return;
        };
        self.attempt += 1;
        let attempt = self.attempt;
        if matches!(self.load, Load::Waiting | Load::Failed(_)) {
            self.load = Load::Loading;
        }
        // A new subscription's first answer only catches up; changes after it glow.
        self.live = Some(live::subscribe(
            cx,
            "accounts-list",
            "/accounts",
            live::protocol::query(&accounts::query_pairs(self.show_hidden, self.show_closed)),
        ));
        let path = accounts::read_path(self.show_hidden, self.show_closed);
        let rx = crate::net::spawn(async move {
            let items: Vec<serde_json::Value> = api.get_list(&path).await?;
            let rows = read_rows(items)?;
            // Sync now only needs the connections; a refused read just hides it.
            let connections: Vec<ApiConnection> =
                api.get_list("/connections").await.unwrap_or_default();
            Ok::<_, NetError>((rows, connections))
        });
        cx.spawn(async move |this, cx| {
            let result = rx
                .recv()
                .await
                .unwrap_or_else(|e| Err(NetError::Other(e.to_string())));
            this.update(cx, |this, cx| {
                if attempt != this.attempt {
                    return;
                }
                match result {
                    Ok(((rows, feeds), connections)) => {
                        this.sync.set_connections(connections);
                        this.feeds = feeds;
                        this.set_rows(rows, false, cx);
                        this.load = Load::Loaded;
                        this.report_loaded("server", cx);
                    }
                    Err(e) => {
                        report::event(
                            cx,
                            "accounts_failed",
                            serde_json::json!({"error": e.to_string()}),
                        );
                        this.load = Load::Failed(crate::kit::notice::read_failure(&e));
                        this.state.update(cx, |s, cx| s.request_failed(&e, cx));
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn signed_out(&mut self, cx: &mut Context<Self>) {
        self.options = None;
        self.attempt += 1;
        self.live = None;
        self.load = Load::Waiting;
        self.sync.clear();
        self.glows.clear();
        self.set_rows(Vec::new(), false, cx);
        cx.notify();
    }

    fn report_loaded(&self, source: &str, cx: &mut Context<Self>) {
        report::event(
            cx,
            "accounts_loaded",
            serde_json::json!({
                "source": source,
                "accounts": self.rows.len(),
                "groups": self.groups.iter().map(|g| serde_json::json!({
                    "key": g.key,
                    "count": g.rows.len(),
                    "subtotal": g.subtotal.amount,
                    "subgroups": g.subgroups.iter().map(|s| serde_json::json!({
                        "key": s.key, "count": s.rows.len(), "subtotal": s.subtotal.amount,
                    })).collect::<Vec<_>>(),
                })).collect::<Vec<_>>(),
                "show_hidden": self.show_hidden,
                "show_closed": self.show_closed,
                "sync_now": self.sync.offers(),
            }),
        );
    }

    /// Replace the rows, keeping the focus on the same item; `glow` lights what changed.
    fn set_rows(
        &mut self,
        rows: Vec<AccountRow>,
        glow: bool,
        cx: &mut Context<Self>,
    ) -> Vec<String> {
        let keep = self
            .items
            .get(self.selected)
            .cloned()
            .map(|i| self.item_key(&i));
        let lit = if glow {
            self.glows.update(&self.rows, &rows, Instant::now())
        } else {
            Vec::new()
        };
        self.rows = rows;
        self.groups = accounts::listed_groups(&self.rows);
        self.rebuild_items();
        if let Some(key) = keep
            && let Some(ix) = self.items.iter().position(|i| self.item_key(i) == key)
        {
            self.selected = ix;
        }
        self.selected = self.selected.min(self.items.len().saturating_sub(1));
        if !lit.is_empty() {
            self.glow_started(cx);
        }
        lit
    }

    fn rebuild_items(&mut self) {
        self.items = accounts::items(&self.groups, &self.collapsed);
    }

    /// A stable name for an item across rebuilds.
    fn item_key(&self, item: &Item) -> String {
        match *item {
            Item::Group { group } => format!("g:{}", self.groups[group].key),
            Item::Subgroup { group, subgroup } => format!(
                "s:{}:{}",
                self.groups[group].key, self.groups[group].subgroups[subgroup].key
            ),
            Item::Account { group, row } => format!("a:{}", self.groups[group].rows[row].id),
        }
    }

    // ---- live updates ---------------------------------------------------------------------------

    fn on_live(&mut self, ev: &LiveEvent, cx: &mut Context<Self>) {
        match ev {
            LiveEvent::Answer {
                id,
                status,
                body,
                first,
            } if self.live.as_ref().is_some_and(|s| s.id() == id) => {
                if *status != 200 {
                    report::event(
                        cx,
                        "accounts_live_failed",
                        serde_json::json!({"status": status}),
                    );
                    return;
                }
                let items = body.get("items").unwrap_or(body);
                let Some(Ok((rows, feeds))) = items.as_array().map(|a| read_rows(a.clone())) else {
                    return;
                };
                self.feeds = feeds;
                if rows == self.rows && matches!(self.load, Load::Loaded) {
                    return;
                }
                let lit = self.set_rows(rows, !*first, cx);
                self.load = Load::Loaded;
                let agent = agent_panel::agent_name(cx);
                report::event(
                    cx,
                    "accounts_live",
                    serde_json::json!({"accounts": self.rows.len(), "glowing": lit,
                        "caught_up": *first, "by_agent": self.agent_glows(&lit), "agent": agent.to_string()}),
                );
                cx.notify();
            }
            LiveEvent::Changed(c) if self.live.is_some() => {
                self.glows.notice(c, Instant::now());
            }
            _ => {}
        }
    }

    fn agent_glows(&self, ids: &[String]) -> Vec<String> {
        let now = Instant::now();
        ids.iter()
            .filter(|id| self.glows.get(id, now).is_some_and(|(g, _)| g.by_agent))
            .cloned()
            .collect()
    }

    /// Redraw once a glow ends (with reduced motion nothing animates in between).
    fn glow_started(&mut self, cx: &mut Context<Self>) {
        self.glow_timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(accounts::GLOW + std::time::Duration::from_millis(50))
                .await;
            this.update(cx, |this, cx| {
                this.glows.prune(Instant::now());
                cx.notify();
            })
            .ok();
        }));
    }

    // ---- moving and opening ---------------------------------------------------------------------

    fn select(&mut self, ix: usize, cx: &mut Context<Self>) {
        if self.items.is_empty() {
            return;
        }
        self.selected = ix.min(self.items.len() - 1);
        self.scroll.scroll_to_item(self.selected);
        cx.notify();
    }

    fn row(&self, item: &Item) -> Option<&AccountRow> {
        match *item {
            Item::Account { group, row } => self.groups.get(group)?.rows.get(row),
            _ => None,
        }
    }

    fn item_label(&self, item: &Item) -> String {
        match *item {
            Item::Group { group } => {
                let g = &self.groups[group];
                accounts::group_label(g, !self.collapsed.contains(g.key))
            }
            Item::Subgroup { group, subgroup } => {
                let g = &self.groups[group];
                accounts::subgroup_label(g, &g.subgroups[subgroup])
            }
            Item::Account { group, row } => self.groups[group].rows[row].accessible_label(),
        }
    }

    /// The focused item as the agent's anchor: an account, or a group's subtotal.
    fn item_anchor(&self, item: &Item) -> Anchor {
        match self.row(item) {
            Some(r) => account_anchor(r),
            None => Anchor::page_item(
                &Route::Accounts,
                format!("Accounts: {}", self.item_label(item)),
            ),
        }
    }

    fn open_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = self.items.get(self.selected).cloned() else {
            return;
        };
        if let Some(kind) = agent_panel::take_pick(cx) {
            let anchor = self.item_anchor(&item);
            agent_panel::ask(kind, vec![anchor], window, cx);
            return;
        }
        match item {
            Item::Group { group } => {
                let key = self.groups[group].key.to_string();
                let open = !self.collapsed.remove(&key);
                if open {
                    self.collapsed.insert(key.clone());
                }
                self.rebuild_items();
                self.save_collapsed();
                report::event(
                    cx,
                    "accounts_group",
                    serde_json::json!({"group": key, "open": !open}),
                );
                cx.notify();
            }
            Item::Subgroup { .. } => {}
            Item::Account { .. } => {
                let Some(r) = self.row(&item) else { return };
                let route = Route::Account {
                    id: r.id.clone(),
                    name: r.name.clone(),
                };
                report::event(
                    cx,
                    "item_opened",
                    serde_json::json!({"page": "accounts", "item": r.name}),
                );
                shell::navigate(route, window, cx);
            }
        }
    }

    fn synced(&self, r: &AccountRow, now: i64) -> (String, Option<String>) {
        let feed = self.feeds.get(&r.id).cloned().unwrap_or_default();
        synced_words(&feed, self.sync.connections(), now)
    }

    fn save_collapsed(&self) {
        if let Some(dir) = &self.collapsed_dir
            && let Err(e) = accounts::save_collapsed(dir, &self.collapsed)
        {
            log::warn!("could not remember the folded account groups: {e}");
        }
    }

    // ---- toggles and Sync now ---------------------------------------------------------------------

    fn set_show_hidden(&mut self, on: bool, cx: &mut Context<Self>) {
        if self.show_hidden != on {
            self.show_hidden = on;
            report::event(
                cx,
                "accounts_toggle",
                serde_json::json!({"show_hidden": on}),
            );
            self.reload(cx);
        }
    }

    fn set_show_closed(&mut self, on: bool, cx: &mut Context<Self>) {
        if self.show_closed != on {
            self.show_closed = on;
            report::event(
                cx,
                "accounts_toggle",
                serde_json::json!({"show_closed": on}),
            );
            self.reload(cx);
        }
    }

    fn sync_now(&mut self, cx: &mut Context<Self>) {
        let pending = self.sync.start(&self.state, cx);
        cx.notify();
        let Some(pending) = pending else { return };
        cx.spawn(async move |this, cx| {
            let result = pending.answer().await;
            this.update(cx, |this, cx| this.sync_done(result, cx)).ok();
        })
        .detach();
    }

    fn sync_done(
        &mut self,
        result: Result<Vec<accounts::SyncEntry>, NetError>,
        cx: &mut Context<Self>,
    ) {
        let state = self.state.clone();
        self.sync.finish(result, &state, cx);
        // What a sync changes reaches the page and the sidebar over the live socket; read
        // again too, for the connections' request limits and a socket that is down. The
        // subscription stays, and what the read changed glows as a live change does.
        self.read_after_sync(cx);
        cx.notify();
    }

    fn read_after_sync(&mut self, cx: &mut Context<Self>) {
        if self.state.read(cx).config.synthetic {
            self.reload(cx);
            return;
        }
        let Some(api) = self.state.read(cx).api.clone() else {
            return;
        };
        self.attempt += 1;
        let attempt = self.attempt;
        let path = accounts::read_path(self.show_hidden, self.show_closed);
        let rx = crate::net::spawn(async move {
            let rows: Vec<ApiAccount> = api.get_list(&path).await?;
            let connections: Vec<ApiConnection> =
                api.get_list("/connections").await.unwrap_or_default();
            Ok::<_, NetError>((rows, connections))
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok((rows, connections))) = rx.recv().await else {
                return;
            };
            this.update(cx, |this, cx| {
                if attempt != this.attempt {
                    return;
                }
                this.sync.set_connections(connections);
                let rows: Vec<AccountRow> = rows.into_iter().map(AccountRow::from).collect();
                if rows != this.rows {
                    this.set_rows(rows, true, cx);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
}

/// The anchor for an account row: the server's account anchor, with the account's id.
fn account_anchor(r: &AccountRow) -> Anchor {
    Anchor::account(&r.id, format!("Account · {}", r.name))
}

/// The Lucide icon an account shows (the Accounts list, the account page's header).
pub(crate) fn icon_name(icon: AccountIcon) -> IconName {
    use AccountIcon as A;
    match icon {
        A::Landmark => IconName::Landmark,
        A::PiggyBank => IconName::PiggyBank,
        A::Banknote => IconName::Banknote,
        A::CreditCard => IconName::CreditCard,
        A::ChartLine => IconName::ChartLine,
        A::HandCoins => IconName::HandCoins,
        A::House => IconName::House,
        A::LandPlot => IconName::LandPlot,
        A::Car => IconName::Car,
        A::Sailboat => IconName::Sailboat,
        A::Caravan => IconName::Caravan,
        A::Gem => IconName::Gem,
        A::Palette => IconName::Palette,
        A::Wrench => IconName::Wrench,
        A::Package => IconName::Package,
        A::Wallet => IconName::Wallet,
    }
}

/// The small star before a favorite's name in the lists that group accounts (server #1580): not
/// a control, and the row's spoken name says "Favorite" for it.
pub(crate) fn favorite_mark(selector: String, cx: &App) -> impl IntoElement {
    div()
        .debug_selector(move || selector)
        .flex_shrink_0()
        .text_color(hsla(tokens(cx).accent))
        .child(Icon::new(IconName::StarFill).size(rems(0.75)))
}

impl Focusable for AccountsPage {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Page for AccountsPage {
    fn route(&self) -> Route {
        Route::Accounts
    }

    fn draws_header(&self) -> bool {
        true
    }

    fn commands(&self) -> &'static [CommandId] {
        if self.sync.offers() {
            &[CommandId::SyncNow]
        } else {
            &[]
        }
    }

    fn anchor(&self, window: &Window, cx: &App) -> Option<Anchor> {
        if !self.focus.contains_focused(window, cx) {
            return None;
        }
        self.items.get(self.selected).map(|i| self.item_anchor(i))
    }
}

/// The balance column's least width; it is measured from the UI font for seven figures (L52).
const BALANCE_W: f32 = 150.0;

impl Render for AccountsPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = tokens(cx);
        let focused = self.focus.contains_focused(window, cx);
        let now_glow = Instant::now();
        let reduced_motion = crate::appearance::Appearance::global(cx).reduced_motion;
        if self.glows.prune(now_glow) && !reduced_motion {
            window.request_animation_frame();
        }
        let agent = agent_panel::agent_name(cx);
        let offers_sync = self.sync.offers();

        let state_words: Option<SharedString> = match &self.load {
            Load::Waiting => Some("The accounts appear here once you are signed in.".into()),
            Load::Loading if self.rows.is_empty() => Some("Loading accounts…".into()),
            Load::Failed(e) => Some(format!("Could not load accounts: {e}").into()),
            _ if self.rows.is_empty() => Some(NO_ACCOUNTS.into()),
            _ => None,
        };

        let now = crate::agent::time::now();
        // Last synced is for connected accounts: without one the column says nothing.
        let any_synced = self.rows.iter().any(|r| self.synced(r, now).1.is_some());
        let mut columns = vec![
            Column::fill("account", "Account"),
            Column::words("synced-through", "Synced through", rems(10.)),
        ];
        if any_synced {
            columns.push(Column::words("last-synced", "Last synced", rems(15.)));
        }
        columns.extend([Column::new(
            "balance",
            "Balance",
            table::Width::Measured(Sample::Balance, Text::BASE, BALANCE_W),
            table::Align::End,
        )]);
        let mut rows = Vec::with_capacity(self.items.len());
        for (ix, item) in self.items.iter().enumerate() {
            let mut label = self.item_label(item);
            let glow = self.row(item).and_then(|r| self.glows.get(&r.id, now_glow));
            if let Some(r) = self.row(item)
                && let (through, Some(last)) = self.synced(r, now)
            {
                label.push_str(&format!(", synced through {through}, last synced {last}"));
            }
            if let Some((g, _)) = glow {
                label.push_str(", just changed");
                if g.by_agent {
                    label.push_str(&format!(" by {agent}"));
                }
                if !g.previous.spoken().is_empty() {
                    label.push_str(", ");
                    label.push_str(&g.previous.spoken());
                }
            }
            let muted = hsla(t.text_secondary);
            let row = match *item {
                Item::Group { group } => {
                    let g = &self.groups[group];
                    let open = !self.collapsed.contains(g.key);
                    Row::group(format!("item-{ix}"), label)
                        .cell(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .text_xs()
                                .text_color(muted)
                                .child(
                                    Icon::new(if open {
                                        IconName::ChevronDown
                                    } else {
                                        IconName::ChevronRight
                                    })
                                    .small(),
                                )
                                .child(g.label.to_uppercase())
                                .child(
                                    div()
                                        .font_weight(gpui::FontWeight::NORMAL)
                                        .child(format!("· {}", g.rows.len())),
                                ),
                        )
                        .cell(div())
                        .when(any_synced, |r| r.cell(div()))
                        .cell(div().text_xs().child(g.subtotal.display()))
                }
                Item::Subgroup { group, subgroup } => {
                    let s = &self.groups[group].subgroups[subgroup];
                    Row::item(format!("item-{ix}"), label)
                        .cell(
                            div()
                                .pl(px(24.0))
                                .text_xs()
                                .text_color(muted)
                                .child(s.label),
                        )
                        .cell(div())
                        .when(any_synced, |r| r.cell(div()))
                        .cell(
                            div()
                                .text_xs()
                                .text_color(muted)
                                .child(s.subtotal.display()),
                        )
                }
                Item::Account { group, row } => {
                    let r = &self.groups[group].rows[row];
                    let tint = glow.map(|(_, strength)| {
                        hsla(t.accent).opacity(if reduced_motion {
                            0.22
                        } else {
                            0.10 + 0.30 * strength
                        })
                    });
                    let by_agent = glow.is_some_and(|(g, _)| g.by_agent);
                    let previous = glow.map(|(g, _)| g.previous.clone()).unwrap_or_default();
                    let balance = r.balance_display().unwrap_or_else(|| "—".into());
                    let badge = |text: String, colour: gpui::Hsla| {
                        div()
                            .flex_shrink_0()
                            .px_1()
                            .rounded_sm()
                            .border_1()
                            .border_color(colour)
                            .text_color(colour)
                            .text_xs()
                            .child(text)
                    };
                    let (through, last) = self.synced(r, now);
                    let type_words = r.type_label();
                    let name = div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .min_w_0()
                        .pl(px(8.0))
                        .child(
                            div()
                                .id(SharedString::from(format!("account-type-{ix}")))
                                .flex_shrink_0()
                                .text_color(muted)
                                .tooltip(move |w, cx| {
                                    gpui_component::tooltip::Tooltip::new(type_words.clone())
                                        .build(w, cx)
                                })
                                .child(Icon::new(icon_name(r.icon())).small()),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .min_w_0()
                                .child(
                                    div()
                                        .flex()
                                        .gap_2()
                                        .items_center()
                                        .overflow_hidden()
                                        .whitespace_nowrap()
                                        .when_some(previous.name.clone(), |d, old| {
                                            d.child(
                                                div().line_through().text_color(muted).child(old),
                                            )
                                        })
                                        .when(r.favorite, |d| {
                                            d.child(favorite_mark(format!("favorite-{ix}"), cx))
                                        })
                                        .child(
                                            div()
                                                .min_w_0()
                                                .overflow_hidden()
                                                .font_weight(gpui::FontWeight::MEDIUM)
                                                .text_ellipsis()
                                                .child(r.name.clone()),
                                        )
                                        .when(r.hidden, |d| d.child(badge("hidden".into(), muted)))
                                        .when(r.closed, |d| {
                                            d.child(badge("closed".into(), hsla(t.warning)))
                                        })
                                        .when(by_agent, |d| {
                                            d.child(badge(agent.to_string(), hsla(t.agent)))
                                        }),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .font_family(crate::fonts::monospace())
                                        .text_color(muted)
                                        .overflow_hidden()
                                        .whitespace_nowrap()
                                        .text_ellipsis()
                                        .child(r.path.clone()),
                                ),
                        );
                    Row::item(format!("item-{ix}"), label)
                        .tint(tint)
                        .cell(name)
                        .cell(div().text_sm().truncate().child(through))
                        .when(any_synced, |row| {
                            row.cell(div().text_sm().truncate().child(last.unwrap_or_default()))
                        })
                        .cell(
                            div()
                                .flex()
                                .gap_2()
                                .whitespace_nowrap()
                                .when_some(previous.balance.clone(), |d, old| {
                                    d.child(div().line_through().text_color(muted).child(old))
                                })
                                .child(
                                    div()
                                        .text_color(hsla(if r.is_negative() {
                                            t.negative
                                        } else {
                                            t.text
                                        }))
                                        .child(balance),
                                ),
                        )
                }
            };
            // A screen reader's press reaches a row out of view (#38); selecting scrolls it
            // into view. Its focus selects the row without opening it.
            let row = row
                .on_press(Rc::new(ui::pressed(cx, move |this, window, cx| {
                    window.focus(&this.focus, cx);
                    this.select(ix, cx);
                    this.open_selected(window, cx);
                })))
                .on_focus(Rc::new(ui::pressed(cx, move |this, window, cx| {
                    window.focus(&this.focus, cx);
                    this.select(ix, cx);
                })));
            rows.push(row);
        }
        let mut list = Table::new(
            "accounts-list",
            format!("Accounts, {} accounts", self.rows.len()),
            columns,
        )
        .rows(rows)
        .focused((!self.items.is_empty()).then_some(self.selected))
        .track_focus(&self.focus)
        .scroll(&self.scroll)
        .row_selector("page-item")
        .end_width(rems(0.))
        .render(window, cx)
        .tab_stop(true)
        .on_action(cx.listener(|this, _: &SelectNext, _, cx| this.select(this.selected + 1, cx)))
        .on_action(cx.listener(|this, _: &SelectPrev, _, cx| {
            this.select(this.selected.saturating_sub(1), cx)
        }))
        .on_action(
            cx.listener(|this, _: &SelectPageDown, _, cx| {
                this.select(this.selected + PAGE_STEP, cx)
            }),
        )
        .on_action(cx.listener(|this, _: &SelectPageUp, _, cx| {
            this.select(this.selected.saturating_sub(PAGE_STEP), cx)
        }))
        .on_action(cx.listener(|this, _: &SelectFirst, _, cx| this.select(0, cx)))
        .on_action(cx.listener(|this, _: &SelectLast, _, cx| this.select(usize::MAX, cx)))
        .on_action(cx.listener(|this, _: &OpenItem, window, cx| this.open_selected(window, cx)))
        .p_1()
        .rounded_md()
        .border_2()
        .border_color(ui::focus_border(focused, cx));
        if let Some(words) = state_words.clone() {
            list = list.child(
                div()
                    .id("accounts-state")
                    .role(Role::Status)
                    .aria_label(words.clone())
                    .p_2()
                    .text_color(hsla(match self.load {
                        Load::Failed(_) => t.negative,
                        _ => t.text_secondary,
                    }))
                    .child(words),
            );
        }

        let hidden = self.show_hidden;
        let closed = self.show_closed;
        let toggles = div()
            .flex()
            .gap_4()
            .text_sm()
            .text_color(hsla(t.text_secondary))
            .child(ui::tagged(
                "show-hidden",
                Checkbox::new("show-hidden")
                    .label("Show hidden")
                    .checked(hidden)
                    .tab_stop(true)
                    .on_press(ui::pressed(cx, |this, _, cx| {
                        this.set_show_hidden(!this.show_hidden, cx)
                    })),
            ))
            .child(ui::tagged(
                "show-closed",
                Checkbox::new("show-closed")
                    .label("Show closed")
                    .checked(closed)
                    .tab_stop(true)
                    .on_press(ui::pressed(cx, |this, _, cx| {
                        this.set_show_closed(!this.show_closed, cx)
                    })),
            ));

        // The page header (§17.4), as every page's: Back and Forward, the title, what adds to it.
        let header = PageHeader::new("Accounts").menu(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_3()
                .child(ui::tagged(
                    "add-account",
                    ui::button("add-account", "Add account…")
                        .on_press(ui::pressed(cx, |this, w, cx| {
                            this.open_create(AccountTask::Add, w, cx)
                        })),
                ))
                .child(ui::tagged(
                    "add-asset",
                    ui::button("add-asset", "Add asset…")
                        .on_press(ui::pressed(cx, |this, w, cx| {
                            this.open_create(AccountTask::Asset, w, cx)
                        })),
                ))
                .when_some(self.sync.button(), |d, b| {
                    d.child(ui::tagged(
                        "page-sync-now",
                        b.on_press(ui::pressed(cx, |this, _, cx| this.sync_now(cx))),
                    ))
                }),
        );

        div()
            .id("page")
            .role(Role::Main)
            .aria_label("Accounts")
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .gap_3()
            .p_4()
            .when(offers_sync, |d| {
                d.on_action(cx.listener(|this, _: &SyncNow, _, cx| this.sync_now(cx)))
            })
            .child(header)
            .children(self.sync.result_el(cx))
            .child(list)
            .child(toggles)
            // Add account and Add asset: the side sheet over the list.
            .children(self.options.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn rows_keep_where_their_transactions_come_from() {
        let (rows, feeds) = read_rows(vec![
            json!({"id": "a1", "name": "Everyday Checking", "type": "checking",
                   "balance": "10.00", "feed_provider": "simplefin", "connection_id": "c1"}),
            json!({"id": "a2", "name": "Cash Jar", "type": "cash", "balance": "5.00"}),
        ])
        .unwrap();
        assert_eq!(rows.len(), 2);
        let connections = vec![ApiConnection {
            id: "c1".into(),
            provider: "simplefin".into(),
            status: "active".into(),
            next_fetch_at: None,
            last_fetch_at: Some("2026-12-24T09:00:00Z".into()),
        }];
        let now = crate::agent::time::parse("2026-12-24T09:05:00Z").unwrap();
        let (through, last) = synced_words(&feeds["a1"], &connections, now);
        assert_eq!(through, "SimpleFIN");
        assert!(last.unwrap().ends_with("5 minutes ago"));
        assert_eq!(
            synced_words(&feeds["a2"], &connections, now),
            ("Entered by hand".into(), None)
        );
        // Not read yet: no Last synced; a connection that never fetched says so.
        assert_eq!(synced_words(&feeds["a1"], &[], now).1, None);
        let never = vec![ApiConnection {
            last_fetch_at: None,
            ..connections[0].clone()
        }];
        assert_eq!(
            synced_words(&feeds["a1"], &never, now).1.as_deref(),
            Some("Not synced yet")
        );
        assert!(read_rows(vec![json!({"name": "no id"})]).is_err());
    }
}
