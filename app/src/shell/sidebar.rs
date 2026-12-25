//! The sidebar (issue #3 layout): Purser and the Commands button, "Search every account", then
//! one list of the pages and accounts: Overview, Needs attention
//! (with its count), Bills & income, All accounts, and the accounts by group with subtotals
//! (each group folds; Investments has its Brokerage / Retirement / Other sub-headings with
//! subtotals when its accounts span more than one, as on the web; a group's favorites come first,
//! each with a small star, server #1580), then the account row.
//!
//! The pages-and-accounts list is one tab stop that moves with j/k and opens with Enter, like
//! every list in the app; every entry is also clickable. Choices go to the shell as
//! [`SidebarEvent`]s.
//!
//! The foot is one quiet row that names the signed-in person and opens the account menu above
//! itself: Your account, About Purser, then Sign out after a line (L131, amending L81; the
//! status line names the server, the sidebar the person). The
//! accounts say when they could not be read and when there are none, in the web's words; the
//! folded groups are remembered between runs in `$XDG_CONFIG_HOME/purser-desktop/sidebar.toml`,
//! as the web keeps them per browser (`purser.sidebar.collapsedGroups`).
//!
//! Spacing (issue #34, DESIGN.md L45) follows the web app's sidebar, in rems so it grows with
//! the text: 14px by 20px padding, 20px between the header, the list and the footer, page rows
//! 36px, accounts 32px, groups 28px, sub-groups 24px, 2px between rows.
//!
//! A group's heading is the accounts list's strongest line (issue #51, DESIGN.md L54): semibold,
//! in the main text colour at the accounts' size, its subtotal semibold too; every group but the
//! first after "All accounts" starts 1rem below the row before it, under a 1px line in the border
//! colour. Sub-groups stay small and secondary, so the levels read group, sub-group, account.
//!
//! Its width steps with the window's: 20rem from an 80rem window (the owner's choice over the
//! web's 17rem, so account names and balances fit side by side even in a monospace font), 18rem
//! from 75rem (a 1260px GNOME window at 20rem left the page too little room for the register),
//! and 16rem below, so a narrow window's page does not lose width (#32). The window's width is
//! its own, without the shadow a floating client-side window draws around itself.

use crate::accounts::{favorite_name, favorites_first};
use crate::appearance::{hsla, tokens};
use crate::commands::{CommandId, LIST, OpenItem, SelectFirst, SelectLast, SelectNext, SelectPrev};
use crate::kit::controls::{self, Kind};
use crate::kit::menu::{At, Item, Menu};
use crate::model::{AccountSummary, Connection};
use crate::nav::Route;
use crate::pages::accounts::favorite_mark;
use crate::report;
use crate::shell::chrome;
use crate::shell::state::AppState;
use crate::ui;
use crate::ui::PressExt as _;
use gpui::{
    AnyElement, App, Bounds, Context, Decorations, Entity, EventEmitter, FocusHandle, Focusable,
    IntoElement, MouseDownEvent, MouseUpEvent, Pixels, Rems, Render, Role, SharedString, Window,
    div, prelude::*, px, rems,
};
use gpui_component::button::Button;
use gpui_component::input::{Input, InputEvent, InputState};
use gpui_component::{ElementExt as _, Icon, Selectable as _, Sizable as _};
use gpui_kit_assets::IconName;
use std::cell::Cell;
use std::collections::HashSet;
use std::rc::Rc;

pub enum SidebarEvent {
    Navigate(Route),
    Search(String),
    SignOut,
    OpenPalette,
    About,
}

/// An item of the account menu at the sidebar's foot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AccountEntry {
    YourAccount,
    About,
    SignOut,
}

/// The account menu, in order: the registry's names, so the menu and the palette say the same.
/// Sign out is set off by a line and is not drawn as destructive: it asks nothing and loses
/// nothing at the server (the negative colour is for what a confirmation guards, DESIGN.md §17.4).
pub fn account_items() -> Vec<Item<AccountEntry>> {
    let name = |c: CommandId| crate::commands::spec(c).name;
    vec![
        Item::new(
            AccountEntry::YourAccount,
            "your-account",
            name(CommandId::YourAccount),
        ),
        Item::new(AccountEntry::About, "about", name(CommandId::About)),
        Item::new(AccountEntry::SignOut, "sign-out", name(CommandId::SignOut)).group(),
    ]
}

/// What a screen reader hears for the account row: what it is, then who is signed in.
pub fn account_row_name(user: Option<&str>) -> String {
    match user {
        Some(user) => format!("Account, signed in as {user}"),
        None => "Account".into(),
    }
}

/// The folded groups, as last saved in `dir`; a missing or unreadable file folds nothing.
pub fn load_folded(dir: &std::path::Path) -> HashSet<String> {
    #[derive(serde::Deserialize)]
    struct File {
        #[serde(default)]
        collapsed_groups: Vec<String>,
    }
    std::fs::read_to_string(dir.join(FOLDS_FILE))
        .ok()
        .and_then(|t| toml::from_str::<File>(&t).ok())
        .map(|f| f.collapsed_groups.into_iter().collect())
        .unwrap_or_default()
}

/// Remember the folded groups (written whole, then renamed into place).
pub fn save_folded(dir: &std::path::Path, folded: &HashSet<String>) -> std::io::Result<()> {
    let mut keys: Vec<&String> = folded.iter().collect();
    keys.sort();
    let text = toml::to_string(&serde_json::json!({ "collapsed_groups": keys }))
        .map_err(std::io::Error::other)?;
    std::fs::create_dir_all(dir)?;
    let tmp = dir.join(format!("{FOLDS_FILE}.tmp"));
    std::fs::write(&tmp, text)?;
    std::fs::rename(tmp, dir.join(FOLDS_FILE))
}

const FOLDS_FILE: &str = "sidebar.toml";

/// One entry of the pages-and-accounts list.
#[derive(Clone, Debug, PartialEq)]
pub enum NavItem {
    Page(Route),
    AllAccounts,
    Group {
        key: &'static str,
        label: &'static str,
        subtotal: String,
        /// The subtotal is below zero: it keeps the negative colour.
        negative: bool,
        open: bool,
    },
    /// An investment sub-group's heading and subtotal (Enter does nothing on it).
    Subgroup {
        label: &'static str,
        subtotal: String,
    },
    Account {
        route: Route,
        balance: Option<String>,
        negative: bool,
        /// A favorite: first in its group, a star before its name (server #1580).
        favorite: bool,
    },
}

impl NavItem {
    /// Whether the entry at `ix` of `items` is a group heading set off by a line and 1rem of
    /// space (issue #51): every group but one directly under "All accounts".
    pub fn starts_section(items: &[NavItem], ix: usize) -> bool {
        matches!(items.get(ix), Some(NavItem::Group { .. }))
            && ix > 0
            && !matches!(items.get(ix - 1), Some(NavItem::AllAccounts))
    }

    /// The same entry's name across changes of the list (an account keeps its own when it is
    /// renamed or moves up as a favorite).
    fn key(&self) -> String {
        match self {
            NavItem::Page(r) => format!("p:{}", r.kind()),
            NavItem::AllAccounts => "all".into(),
            NavItem::Group { key, .. } => format!("g:{key}"),
            NavItem::Subgroup { label, .. } => format!("s:{label}"),
            NavItem::Account { route, .. } => match route {
                Route::Account { id, .. } => format!("a:{id}"),
                _ => format!("a:{}", route.title()),
            },
        }
    }

    /// What a screen reader hears.
    pub fn accessible_label(&self, current: &Route, attention: Option<&str>) -> String {
        let here = |r: &Route| {
            if current.marks(r) {
                ", current page"
            } else {
                ""
            }
        };
        match self {
            NavItem::Page(r) => {
                let count = match (r, attention) {
                    (Route::NeedsAttention { .. }, Some(words)) => format!(", {words}"),
                    _ => String::new(),
                };
                format!("{}{count}{}", r.title(), here(r))
            }
            NavItem::AllAccounts => format!("All accounts{}", here(&Route::Accounts)),
            NavItem::Group {
                label,
                subtotal,
                open,
                ..
            } => format!(
                "{label}, {subtotal}, {}",
                if *open { "expanded" } else { "collapsed" }
            ),
            NavItem::Subgroup { label, subtotal } => format!("{label}, {subtotal}"),
            NavItem::Account {
                route,
                balance,
                favorite,
                ..
            } => format!(
                "{}{}{}",
                favorite_name(*favorite, &route.title()),
                balance
                    .as_ref()
                    .map(|b| format!(", {b}"))
                    .unwrap_or_default(),
                here(route)
            ),
        }
    }
}

/// The sidebar's widths (DESIGN.md L45): wide from an 80rem (1280px) window, medium from 75rem
/// (1200px), narrow below.
pub const WIDE: Rems = rems(20.0);
pub const MEDIUM: Rems = rems(18.0);
pub const NARROW: Rems = rems(16.0);
pub const WIDE_FROM: Rems = rems(80.0);
pub const MEDIUM_FROM: Rems = rems(75.0);

/// The window's own width: the viewport without the shadow and resize edges a floating
/// client-side window draws around itself (`chrome::decorate`), which are not the window's room.
pub fn window_width(window: &Window) -> Pixels {
    let mut width = window.viewport_size().width;
    if let Decorations::Client { tiling } = window.window_decorations() {
        if !tiling.left {
            width -= chrome::SHADOW;
        }
        if !tiling.right {
            width -= chrome::SHADOW;
        }
    }
    width
}

/// The sidebar's width for a window `window_width` wide, both in rems.
pub fn width_for(window_width: Rems) -> Rems {
    if window_width.0 >= WIDE_FROM.0 {
        WIDE
    } else if window_width.0 >= MEDIUM_FROM.0 {
        MEDIUM
    } else {
        NARROW
    }
}

pub struct Sidebar {
    state: Entity<AppState>,
    search: Entity<InputState>,
    nav_focus: FocusHandle,
    selected: usize,
    /// The selected entry's [`NavItem::key`]: the selection stays on it when the list reorders.
    selected_key: Option<String>,
    collapsed: HashSet<String>,
    current: Route,
    /// The last width reported to the desktop suite (`sidebar_width`).
    reported_width: Option<Rems>,
    /// The account menu, while it is open.
    menu: Option<Menu<AccountEntry>>,
    /// The account row's tab stop (the menu gives the focus back to it) and its place (the menu
    /// opens above it).
    account_focus: FocusHandle,
    account_at: Rc<Cell<Bounds<Pixels>>>,
    /// A pointer press on the account row began while its menu was open: the press outside the
    /// menu has closed it, so the click that ends the press must not open it again.
    press_closed_menu: bool,
}

impl EventEmitter<SidebarEvent> for Sidebar {}

impl Sidebar {
    pub fn new(state: Entity<AppState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search every account"));
        cx.subscribe_in(&search, window, |_, input, ev: &InputEvent, window, cx| {
            if let InputEvent::PressEnter { .. } = ev {
                let q = input.read(cx).value().trim().to_string();
                if !q.is_empty() {
                    input.update(cx, |s, cx| s.set_value("", window, cx));
                    cx.emit(SidebarEvent::Search(q));
                }
            }
        })
        .detach();
        cx.observe(&state, |this, _, cx| {
            if let Some(key) = this.selected_key.clone()
                && let Some(ix) = this.items(cx).iter().position(|i| i.key() == key)
            {
                this.selected = ix;
            }
            cx.notify();
        })
        .detach();
        let collapsed = state
            .read(cx)
            .config
            .config_dir
            .as_deref()
            .map(load_folded)
            .unwrap_or_default();
        Sidebar {
            state,
            search,
            nav_focus: cx.focus_handle().tab_stop(true),
            selected: 0,
            selected_key: None,
            collapsed,
            current: Route::Overview,
            reported_width: None,
            menu: None,
            account_focus: cx.focus_handle().tab_stop(true),
            account_at: Rc::default(),
            press_closed_menu: false,
        }
    }

    /// Whether the account menu is open.
    pub fn account_menu_open(&self) -> bool {
        self.menu.is_some()
    }

    /// The account row's tab stop.
    pub fn account_focus(&self) -> &FocusHandle {
        &self.account_focus
    }

    /// Open the account menu above its row, or close it (the row's press, Enter or Space).
    pub fn toggle_account_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.menu.is_some() {
            self.close_account_menu(window, cx);
            return;
        }
        let menu = Menu::open(
            account_items(),
            At::Above(self.account_at.get()),
            window,
            cx,
        )
        .named("account-menu", "Account");
        report::event(
            cx,
            "account_menu",
            serde_json::json!({"open": true, "items": menu.names()}),
        );
        self.menu = Some(menu);
        cx.notify();
    }

    fn close_account_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(menu) = self.menu.take() {
            menu.close(&self.account_focus, window, cx);
            cx.notify();
        }
    }

    fn choose_account(&mut self, entry: AccountEntry, window: &mut Window, cx: &mut Context<Self>) {
        self.close_account_menu(window, cx);
        cx.emit(match entry {
            AccountEntry::YourAccount => SidebarEvent::Navigate(Route::Settings {
                section: "security".into(),
            }),
            AccountEntry::About => SidebarEvent::About,
            AccountEntry::SignOut => SidebarEvent::SignOut,
        });
    }

    /// The account row (L131): a quiet button as wide as the sidebar's rows, the person's e-mail
    /// address cut with "…" where it does not fit (whole in the tooltip and the spoken name),
    /// drawn chosen and announced expanded while its menu is open (L73).
    fn account_row(&self, user: Option<String>, cx: &mut Context<Self>) -> AnyElement {
        let t = tokens(cx);
        let open = self.menu.is_some();
        let place = self.account_at.clone();
        let (down_at, up_at) = (self.account_at.clone(), self.account_at.clone());
        let shown: SharedString = user.clone().unwrap_or_else(|| "Account".into()).into();
        let button = controls::styled(
            Button::new("sidebar-user")
                .debug_selector(|| "sidebar-user".into())
                .accessibility_id("sidebar-user")
                .accessibility_label(account_row_name(user.as_deref()))
                .track_focus(&self.account_focus)
                .aria_expanded(open)
                .selected(open)
                .w_full()
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap_2()
                        .text_sm()
                        .child(Icon::new(IconName::CircleUser).small())
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .child(shown),
                        )
                        .child(
                            Icon::new(IconName::ChevronsUpDown)
                                .small()
                                .text_color(hsla(t.text_secondary)),
                        ),
                )
                .on_press(ui::pressed(cx, |this, window, cx| {
                    if std::mem::take(&mut this.press_closed_menu) {
                        return;
                    }
                    this.toggle_account_menu(window, cx);
                })),
            Kind::Quiet,
        );
        let button = match &user {
            Some(user) => button.tooltip(format!("Signed in as {user}")),
            None => button,
        };
        div()
            // In line with the list's rows: the list's own padding and focus border.
            .px(px(6.0))
            .on_prepaint(move |bounds, _, _| place.set(bounds))
            // Before the menu hears the same press as one outside itself and closes.
            .capture_any_mouse_down(cx.listener(move |this, ev: &MouseDownEvent, _, _| {
                this.press_closed_menu =
                    this.menu.is_some() && down_at.get().contains(&ev.position);
            }))
            // A press that leaves the row before it ends is no click: nothing to hold back.
            .capture_any_mouse_up(cx.listener(move |this, ev: &MouseUpEvent, _, _| {
                if !up_at.get().contains(&ev.position) {
                    this.press_closed_menu = false;
                }
            }))
            .child(button)
            .into_any_element()
    }

    /// The page the sidebar marks as current.
    pub fn current(&self) -> &Route {
        &self.current
    }

    pub fn set_current(&mut self, route: Route, cx: &mut Context<Self>) {
        let items = self.items(cx);
        if let Some(ix) = items.iter().position(|i| match i {
            NavItem::Page(r) | NavItem::Account { route: r, .. } => route.marks(r),
            NavItem::AllAccounts => route == Route::Accounts,
            NavItem::Group { .. } | NavItem::Subgroup { .. } => false,
        }) {
            self.selected = ix;
            self.selected_key = Some(items[ix].key());
        }
        self.current = route;
        cx.notify();
    }

    pub fn focus_search(&self, window: &mut Window, cx: &mut App) {
        let handle = self.search.read(cx).focus_handle(cx);
        window.focus(&handle, cx);
    }

    /// Whether the "Search every account" field has the focus.
    pub fn search_focused(&self, window: &Window, cx: &App) -> bool {
        self.search.read(cx).focus_handle(cx).is_focused(window)
    }

    pub fn nav_focus(&self) -> &FocusHandle {
        &self.nav_focus
    }

    /// The list's entries, folded groups' accounts left out.
    pub fn items(&self, cx: &App) -> Vec<NavItem> {
        let session = &self.state.read(cx).session;
        let mut items: Vec<NavItem> = Route::SECTIONS.iter().cloned().map(NavItem::Page).collect();
        items.push(NavItem::AllAccounts);
        for g in &session.groups {
            let open = !self.collapsed.contains(g.key);
            items.push(NavItem::Group {
                key: g.key,
                label: g.label,
                subtotal: g.subtotal_display(),
                negative: g.is_negative(),
                open,
            });
            if !open {
                continue;
            }
            let account = |a: &AccountSummary| NavItem::Account {
                route: Route::Account {
                    id: a.id.clone(),
                    name: a.name.clone(),
                },
                balance: a.balance_display(),
                negative: a.is_negative(),
                favorite: a.favorite,
            };
            // Favorites first, in each group and sub-group; the session keeps the server's order.
            let listed = |accounts: &[AccountSummary]| {
                favorites_first(accounts, |a| a.favorite.then_some(a.name.as_str()))
            };
            if g.subgroups.is_empty() {
                items.extend(listed(&g.accounts).iter().map(account));
            }
            for sub in &g.subgroups {
                items.push(NavItem::Subgroup {
                    label: sub.label,
                    subtotal: sub.subtotal_display(),
                });
                items.extend(listed(&sub.accounts).iter().map(account));
            }
        }
        items
    }

    fn select(&mut self, ix: usize, cx: &mut Context<Self>) {
        let items = self.items(cx);
        if !items.is_empty() {
            self.selected = ix.min(items.len() - 1);
            self.selected_key = Some(items[self.selected].key());
            cx.notify();
        }
    }

    fn activate(&mut self, ix: usize, cx: &mut Context<Self>) {
        let items = self.items(cx);
        let Some(item) = items.get(ix) else { return };
        self.selected = ix;
        self.selected_key = Some(item.key());
        match item {
            NavItem::Page(r) => cx.emit(SidebarEvent::Navigate(r.clone())),
            NavItem::AllAccounts => cx.emit(SidebarEvent::Navigate(Route::Accounts)),
            NavItem::Account { route, .. } => cx.emit(SidebarEvent::Navigate(route.clone())),
            NavItem::Group { key, .. } => {
                if !self.collapsed.remove(*key) {
                    self.collapsed.insert(key.to_string());
                }
                if let Some(dir) = self.state.read(cx).config.config_dir.clone()
                    && let Err(e) = save_folded(&dir, &self.collapsed)
                {
                    log::warn!("could not remember the sidebar's folded groups: {e}");
                }
            }
            NavItem::Subgroup { .. } => {}
        }
        cx.notify();
    }

    fn render_item(
        &self,
        ix: usize,
        item: &NavItem,
        n: usize,
        section: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = tokens(cx);
        let session = &self.state.read(cx).session;
        let attention_words = session.attention_words();
        let attention = session.attention.filter(|n| *n > 0);
        let label = item.accessible_label(&self.current, attention_words.as_deref());
        let selected = ix == self.selected;
        let current = match item {
            NavItem::Page(r) | NavItem::Account { route: r, .. } => self.current.marks(r),
            NavItem::AllAccounts => self.current == Route::Accounts,
            NavItem::Group { .. } | NavItem::Subgroup { .. } => false,
        };
        let row = div()
            .id(("nav", ix))
            .role(Role::ListBoxOption)
            .aria_label(label)
            .aria_position_in_set(ix + 1)
            .aria_size_of_set(n)
            .aria_selected(selected)
            .when(selected, |d| d.aria_active_descendant())
            .debug_selector(move || format!("nav-{ix}"))
            .flex()
            .flex_shrink_0()
            .items_center()
            .gap_2()
            .px(rems(0.625))
            .rounded_md()
            .cursor_pointer()
            .when(selected, |d| d.bg(hsla(t.selected_row)))
            .hover(move |s| s.bg(hsla(t.selected_row)))
            .when(current, |d| {
                d.text_color(hsla(t.accent))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
            })
            // In the scrolled list: a screen reader's press must reach a row out of view (#38).
            .on_press(ui::pressed(cx, move |this, window, cx| {
                window.focus(&this.nav_focus, cx);
                this.activate(ix, cx);
            }));
        let row = match item {
            NavItem::Page(r) => row
                .h(rems(2.25))
                .child(
                    Icon::new(match r {
                        Route::Overview => IconName::LayoutDashboard,
                        Route::NeedsAttention { .. } => IconName::CircleAlert,
                        Route::BillsAndIncome => IconName::CalendarDays,
                        Route::Transactions { .. } => IconName::ArrowLeftRight,
                        Route::Spending => IconName::ChartColumn,
                        Route::Investments => IconName::ChartLine,
                        Route::Budgets => IconName::WalletCards,
                        Route::Import => IconName::FileUp,
                        Route::Settings { .. } => IconName::Settings,
                        _ => IconName::Landmark,
                    })
                    .small(),
                )
                .child(div().flex_1().child(r.title()))
                .when(
                    matches!(r, Route::NeedsAttention { .. }) && attention.is_some(),
                    |d| {
                        d.child(
                            div()
                                .px_2()
                                .rounded_full()
                                .text_xs()
                                .bg(hsla(t.raised))
                                .text_color(hsla(t.warning))
                                .child(attention.unwrap_or_default().to_string()),
                        )
                    },
                ),
            // The accounts section starts 20px below the pages, as the web's does.
            NavItem::AllAccounts => row
                .h(rems(2.0))
                .mt(rems(1.25))
                .text_sm()
                .child(div().flex_1().child("All accounts")),
            NavItem::Group {
                label,
                subtotal,
                negative,
                open,
                ..
            } => row
                .h(rems(1.75))
                // The first group keeps the 6px under "All accounts"; the others' space is above
                // their line (below).
                .when(!section, |d| d.mt(rems(0.375)))
                // The list's strongest line (#51): the accounts' size, semibold, the main colour
                // (the current-page accent never applies: a heading is not a page).
                .text_sm()
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(hsla(t.text))
                .child(div().w(rems(0.75)).child(if *open { "▾" } else { "▸" }))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .child(*label),
                )
                // The group's total, so semibold too; a negative one keeps its colour.
                .child(
                    div()
                        .flex_shrink_0()
                        .when(*negative, |d| d.text_color(hsla(t.negative)))
                        .child(subtotal.clone()),
                ),
            NavItem::Subgroup { label, subtotal } => row
                .h(rems(1.5))
                .pl(rems(1.75))
                .text_xs()
                .text_color(hsla(t.text_secondary))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .child(*label),
                )
                .child(div().flex_shrink_0().child(subtotal.clone())),
            NavItem::Account {
                route,
                balance,
                negative,
                favorite,
                // Not indented, as on the web: the group's arrow and its semibold heading (#51) mark the
                // level, and the name keeps the width.
            } => row
                .h(rems(2.0))
                .text_sm()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap(rems(0.375))
                        .when(*favorite, |d| {
                            d.child(favorite_mark(format!("nav-favorite-{ix}"), cx))
                        })
                        .child(
                            div()
                                .min_w_0()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .child(route.title()),
                        ),
                )
                .when_some(balance.clone(), |d, b| {
                    d.child(
                        div()
                            .flex_shrink_0()
                            // Secondary, so the names lead; a negative balance keeps its colour.
                            .text_color(hsla(if *negative {
                                t.negative
                            } else {
                                t.text_secondary
                            }))
                            .child(b),
                    )
                }),
        };
        if section {
            // A break before the group (#51): 1rem of space, then a 1px line in the border colour
            // directly above its heading. The wrapper has no role, so the accessibility tree and
            // the rows' positions are unchanged.
            div()
                .flex_shrink_0()
                .mt(rems(1.0))
                .border_t_1()
                .border_color(hsla(t.border))
                .child(row)
                .into_any_element()
        } else {
            row.into_any_element()
        }
    }
}

impl Focusable for Sidebar {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.nav_focus.clone()
    }
}

impl Render for Sidebar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = tokens(cx);
        let connection = self.state.read(cx).session.connection.clone();
        let signed_in = matches!(connection, Connection::SignedIn | Connection::Synthetic);
        let items = self.items(cx);
        let n = items.len();
        self.selected = self.selected.min(n.saturating_sub(1));
        let nav_focused = self.nav_focus.contains_focused(window, cx);
        let (accounts_error, no_accounts, user) = {
            let s = self.state.read(cx);
            (
                s.accounts_error.clone(),
                s.session.accounts_loaded && s.session.groups.is_empty(),
                s.session.user.clone(),
            )
        };
        let palette_keys =
            crate::commands::display_keys(crate::commands::spec(CommandId::OpenPalette).keys);
        if !signed_in {
            self.menu = None;
        }
        let menu = self.menu.as_ref().map(|menu| {
            menu.render(
                window,
                cx,
                |this: &mut Self, entry, window, cx| this.choose_account(entry, window, cx),
                |this, window, cx| this.close_account_menu(window, cx),
                |this| this.menu.as_mut(),
            )
        });
        let account_row = signed_in.then(|| self.account_row(user, cx));

        let nav = div()
            .id("sidebar-nav")
            .role(Role::ListBox)
            .aria_label("Pages and accounts")
            .track_focus(&self.nav_focus)
            .tab_stop(true)
            .key_context(LIST)
            .on_action(
                cx.listener(|this, _: &SelectNext, _, cx| this.select(this.selected + 1, cx)),
            )
            .on_action(cx.listener(|this, _: &SelectPrev, _, cx| {
                this.select(this.selected.saturating_sub(1), cx)
            }))
            .on_action(cx.listener(|this, _: &SelectFirst, _, cx| this.select(0, cx)))
            .on_action(cx.listener(|this, _: &SelectLast, _, cx| this.select(usize::MAX, cx)))
            .on_action(cx.listener(|this, _: &OpenItem, _, cx| this.activate(this.selected, cx)))
            .flex()
            .flex_col()
            .gap(px(2.0))
            .p_1()
            .rounded_md()
            .border_2()
            .border_color(ui::focus_border(nav_focused, cx))
            .children(
                items
                    .iter()
                    .enumerate()
                    .map(|(ix, item)| {
                        let section = NavItem::starts_section(&items, ix);
                        self.render_item(ix, item, n, section, cx)
                    })
                    .collect::<Vec<_>>(),
            );

        let window_px = window_width(window);
        let width = width_for(rems(window_px / window.rem_size()));
        if self.reported_width != Some(width) {
            self.reported_width = Some(width);
            report::event(
                cx,
                "sidebar_width",
                serde_json::json!({"window": f32::from(window_px), "rems": width.0}),
            );
        }
        div()
            .id("sidebar")
            .debug_selector(|| "sidebar".into())
            .role(Role::Navigation)
            .aria_label("Sidebar")
            .w(width)
            .h_full()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap(rems(1.25))
            .px(rems(0.875))
            .py(rems(1.25))
            .bg(hsla(t.sidebar))
            .border_r_1()
            .border_color(hsla(t.border))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        ui::heading("app-name", 1, "Purser")
                            .text_xl()
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(hsla(t.accent)),
                    )
                    .child(ui::tagged(
                        "open-palette",
                        ui::command_button("open-palette", "Commands", CommandId::OpenPalette)
                            .tooltip(format!("Command palette ({palette_keys})"))
                            .on_press(ui::pressed(cx, |_, _, cx| {
                                cx.emit(SidebarEvent::OpenPalette)
                            })),
                    )),
            )
            .child(
                div()
                    .id("sidebar-search")
                    .debug_selector(|| "sidebar-search".into())
                    .role(Role::Search)
                    .aria_label("Search every account")
                    .child(Input::new(&self.search).aria_label("Search every account")),
            )
            .child(
                div()
                    .id("sidebar-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(nav)
                    // Under "All accounts": why there are none (the web's words).
                    .when(signed_in, |d| {
                        let words = match (&accounts_error, no_accounts) {
                            (Some(_), _) => {
                                Some(("sidebar-accounts-error", "Could not load the accounts."))
                            }
                            (None, true) => Some(("sidebar-no-accounts", "No accounts yet.")),
                            _ => None,
                        };
                        d.when_some(words, |d, (id, words)| {
                            let failed = accounts_error.is_some();
                            d.child(
                                div()
                                    .id(id)
                                    .debug_selector(move || id.to_string())
                                    .role(if failed { Role::Alert } else { Role::Status })
                                    .aria_label(match &accounts_error {
                                        Some(e) => format!("{words} {e}"),
                                        None => words.to_string(),
                                    })
                                    .px(rems(0.625))
                                    .pt_1()
                                    .text_xs()
                                    .text_color(hsla(if failed {
                                        t.negative
                                    } else {
                                        t.text_secondary
                                    }))
                                    .when_some(accounts_error.clone(), |d, e| {
                                        d.tooltip(move |w, cx| {
                                            gpui_component::tooltip::Tooltip::new(e.clone())
                                                .build(w, cx)
                                        })
                                    })
                                    .child(words),
                            )
                        })
                    }),
            )
            // The footer, set off by a line as the web's is: the account row (L131).
            .when_some(account_row, |d, row| {
                d.child(
                    div()
                        .pt(rems(0.75))
                        .border_t_1()
                        .border_color(hsla(t.border))
                        .child(row),
                )
            })
            .children(menu)
    }
}
