//! The list filters every report and register shares (DESIGN.md §17.3, §17.4; issue #81, L99):
//! which accounts count, and which dates.
//!
//! **Accounts** ([`AccountsFilter`], the web's `PostingAccountFilters`). A button ("Accounts",
//! "Accounts · 2 left out") opens one list of the accounts with a checkbox each, grouped as the
//! sidebar groups them, under a switch between **All except** (every account counts but the ones
//! unchecked: new accounts count too) and **Only these** (only the checked ones count). Account
//! types are behind **Whole types…**, with a switch of their own. What is applied shows beside
//! the button as chips ("Without Mortgage ✕"), each a button that removes it. The server's four
//! parameters stay the model ([`AccountFilter`]): `include_accounts`, `exclude_accounts`,
//! `include_account_types`, `exclude_account_types`, repeated, a single blank for an empty
//! inclusion (the web's `postingAccounts.ts`).
//!
//! **Dates** ([`DateRange`]). A button ("Any date", or the range in words) opens the page's
//! presets and two date fields (`kit::date_field`); Apply sets the range, Clear removes it.
//!
//! Both are views a page keeps as entities and places in its filter row; each tells the page
//! what changed through an event, and the page reads with the new values.
//!
//! ```ignore
//! let accounts = cx.new(|cx| AccountsFilter::new("spending-accounts", cx));
//! cx.subscribe(&accounts, |this, _, AccountsFilterEvent::Changed(f), cx| {
//!     this.filter = f.clone();
//!     this.load(cx);
//! }).detach();
//! // When the accounts read answers:
//! accounts.update(cx, |a, cx| a.set_accounts(filters::Account::list(&body), cx));
//! // In render, in the filter row:
//! row.child(self.accounts.clone())
//!
//! let dates = cx.new(|cx| DateRange::new("tx-dates", "Any date", presets, &today, window, cx));
//! cx.subscribe(&dates, |this, _, DateRangeEvent::Changed(range), cx| { … }).detach();
//! ```

use crate::accounts::type_words;
use crate::appearance::{hsla, tokens};
use crate::kit::controls::{self, Kind};
use crate::kit::date_field::{DateField, DateFieldEvent};
use crate::kit::values;
use crate::model::{GROUPS, group_of};
use crate::ui::PressExt as _;
use gpui::{
    AnyElement, App, Context, Entity, EventEmitter, IntoElement, Render, Role, SharedString,
    WeakEntity, Window, div, prelude::*, px,
};
use gpui_component::Selectable as _;
use gpui_component::Sizable as _;
use gpui_component::button::Button;
use gpui_component::checkbox::Checkbox;
use gpui_component::popover::Popover;
use serde_json::Value;

// ---------------------------------------------------------------------------------------------
// Accounts: the model
// ---------------------------------------------------------------------------------------------

/// The four parameters of the server's posting-account filter, in their order.
pub const KEYS: [&str; 4] = [
    "include_accounts",
    "exclude_accounts",
    "include_account_types",
    "exclude_account_types",
];

/// An account the filter lists.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Account {
    pub id: String,
    pub name: String,
    pub account_type: String,
    pub closed: bool,
}

impl Account {
    /// The accounts of an `/accounts` read, in its order, without the virtual ones (the web
    /// lists every other account, closed ones too).
    pub fn list(body: &Value) -> Vec<Account> {
        body.as_array()
            .map(Vec::as_slice)
            .unwrap_or_default()
            .iter()
            .filter(|a| a["is_virtual"] != true)
            .filter_map(|a| {
                Some(Account {
                    id: a["id"].as_str()?.to_string(),
                    name: a["name"].as_str().unwrap_or_default().to_string(),
                    account_type: a["type"].as_str().unwrap_or_default().to_string(),
                    closed: !a["closed_at"].is_null(),
                })
            })
            .collect()
    }

    /// The name the list shows: "Old Savings (closed)" for a closed account, as the web.
    pub fn label(&self) -> String {
        if self.closed {
            format!("{} (closed)", self.name)
        } else {
            self.name.clone()
        }
    }
}

/// Accounts, or account types.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Which {
    Accounts,
    Types,
}

/// How a list counts: every one but the unchecked, or only the checked.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    #[default]
    AllExcept,
    OnlyThese,
}

/// Every account type the filter offers, in the sidebar's order.
pub fn types() -> Vec<&'static str> {
    GROUPS
        .iter()
        .flat_map(|(_, _, t)| t.iter().copied())
        .collect()
}

/// One applied filter, shown as a chip; [`AccountFilter::remove`] takes it away.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Chip {
    pub label: String,
    pub remove: Remove,
}

/// What removing a chip takes away.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Remove {
    /// One left-out account or type: it counts again.
    Excluded(Which, String),
    /// The whole "only these" list.
    Only(Which),
}

/// Which accounts count. Each dimension (accounts, types) is either an "all except" list or an
/// "only these" list; the server's filter allows both at once, which means "only these, minus
/// those", and [`AccountFilter::from_pairs`] keeps it as that smaller "only these" list.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AccountFilter {
    include_accounts: Option<Vec<String>>,
    exclude_accounts: Vec<String>,
    include_types: Option<Vec<String>>,
    exclude_types: Vec<String>,
}

fn toggle(list: &mut Vec<String>, key: &str) {
    if let Some(i) = list.iter().position(|k| k == key) {
        list.remove(i);
    } else {
        list.push(key.to_string());
    }
}

/// "A", "A and B", "A, B and C".
fn joined(words: &[String]) -> String {
    match words {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

impl AccountFilter {
    /// Read the filter from a query's pairs (a link, a saved view): the four keys, repeated; a
    /// single blank value is an empty inclusion. Other keys are ignored.
    pub fn from_pairs<'a>(pairs: impl IntoIterator<Item = (&'a str, &'a str)>) -> Self {
        let mut f = AccountFilter::default();
        for (k, v) in pairs {
            let (inc, exc) = match k {
                "include_accounts" | "exclude_accounts" => {
                    (&mut f.include_accounts, &mut f.exclude_accounts)
                }
                "include_account_types" | "exclude_account_types" => {
                    (&mut f.include_types, &mut f.exclude_types)
                }
                _ => continue,
            };
            if k.starts_with("include") {
                let list = inc.get_or_insert_with(Vec::new);
                if !v.is_empty() && !list.iter().any(|x| x == v) {
                    list.push(v.to_string());
                }
            } else if !v.is_empty() && !exc.iter().any(|x| x == v) {
                exc.push(v.to_string());
            }
        }
        // Only these, minus those, is a smaller "only these".
        for (inc, exc) in [
            (&mut f.include_accounts, &mut f.exclude_accounts),
            (&mut f.include_types, &mut f.exclude_types),
        ] {
            if let Some(list) = inc {
                list.retain(|k| !exc.contains(k));
                exc.clear();
            }
        }
        f
    }

    /// The query's pairs, in [`KEYS`] order: what the reads send.
    pub fn pairs(&self) -> Vec<(String, String)> {
        let mut out = Vec::new();
        let mut put = |key: &str, inc: Option<&Vec<String>>, exc: &Vec<String>| {
            match inc {
                Some(list) if list.is_empty() => out.push((key.to_string(), String::new())),
                Some(list) => out.extend(list.iter().map(|v| (key.to_string(), v.clone()))),
                None => {}
            }
            let ex = key.replacen("include", "exclude", 1);
            out.extend(exc.iter().map(|v| (ex.clone(), v.clone())));
        };
        put(
            "include_accounts",
            self.include_accounts.as_ref(),
            &self.exclude_accounts,
        );
        put(
            "include_account_types",
            self.include_types.as_ref(),
            &self.exclude_types,
        );
        out
    }

    /// Whether every account counts.
    pub fn is_empty(&self) -> bool {
        *self == AccountFilter::default()
    }

    fn lists(&self, which: Which) -> (&Option<Vec<String>>, &Vec<String>) {
        match which {
            Which::Accounts => (&self.include_accounts, &self.exclude_accounts),
            Which::Types => (&self.include_types, &self.exclude_types),
        }
    }

    fn lists_mut(&mut self, which: Which) -> (&mut Option<Vec<String>>, &mut Vec<String>) {
        match which {
            Which::Accounts => (&mut self.include_accounts, &mut self.exclude_accounts),
            Which::Types => (&mut self.include_types, &mut self.exclude_types),
        }
    }

    pub fn mode(&self, which: Which) -> Mode {
        match self.lists(which).0 {
            Some(_) => Mode::OnlyThese,
            None => Mode::AllExcept,
        }
    }

    /// Whether `key` (an account id or a type) is checked in its list.
    pub fn checked(&self, which: Which, key: &str) -> bool {
        match self.lists(which) {
            (Some(only), _) => only.iter().any(|k| k == key),
            (None, except) => !except.iter().any(|k| k == key),
        }
    }

    /// Check or uncheck `key`.
    pub fn toggle(&mut self, which: Which, key: &str) {
        match self.lists_mut(which) {
            (Some(only), _) => toggle(only, key),
            (None, except) => toggle(except, key),
        }
    }

    /// Switch a list between All except and Only these. What is checked stays checked: only
    /// whether an account the list does not name counts changes. `all` is every key the list
    /// shows.
    pub fn set_mode(&mut self, which: Which, mode: Mode, all: &[String]) {
        if mode == self.mode(which) {
            return;
        }
        let checked: Vec<String> = all
            .iter()
            .filter(|k| self.checked(which, k))
            .cloned()
            .collect();
        let (inc, exc) = self.lists_mut(which);
        match mode {
            Mode::OnlyThese => {
                *inc = Some(checked);
                exc.clear();
            }
            Mode::AllExcept => {
                *exc = all
                    .iter()
                    .filter(|k| !checked.contains(k))
                    .cloned()
                    .collect();
                *inc = None;
            }
        }
    }

    /// Whether `account` counts under the filter (exclusions win; an account must match each
    /// inclusion, as the server reads it).
    pub fn counts(&self, account: &Account) -> bool {
        self.checked(Which::Accounts, &account.id)
            && self.checked(Which::Types, &account.account_type)
    }

    /// How many of `accounts` the filter leaves out.
    pub fn left_out(&self, accounts: &[Account]) -> usize {
        accounts.iter().filter(|a| !self.counts(a)).count()
    }

    /// The button's words: "Accounts", or "Accounts · 2 left out".
    pub fn button_label(&self, accounts: &[Account]) -> String {
        match self.left_out(accounts) {
            0 if self.is_empty() => "Accounts".into(),
            0 => "Accounts · filtered".into(),
            n if n == accounts.len() => "Accounts · none counted".into(),
            n => format!("Accounts · {n} left out"),
        }
    }

    /// What is applied, one chip each: a left-out account or type ("Without Mortgage", "Without
    /// loan accounts"), or an only-these list ("Only Checking and Savings", "Only 5 accounts",
    /// "Only credit card accounts").
    pub fn chips(&self, accounts: &[Account]) -> Vec<Chip> {
        let name = |id: &str| {
            accounts
                .iter()
                .find(|a| a.id == id)
                .map(|a| a.name.clone())
                .unwrap_or_else(|| "an account no longer listed".into())
        };
        let kind = |t: &str| type_words(t).to_lowercase();
        let mut out = Vec::new();
        match &self.include_accounts {
            Some(only) => out.push(Chip {
                label: match only.len() {
                    0 => "No accounts".into(),
                    1..=3 => format!(
                        "Only {}",
                        joined(&only.iter().map(|i| name(i)).collect::<Vec<_>>())
                    ),
                    n => format!("Only {n} accounts"),
                },
                remove: Remove::Only(Which::Accounts),
            }),
            None => out.extend(self.exclude_accounts.iter().map(|id| Chip {
                label: format!("Without {}", name(id)),
                remove: Remove::Excluded(Which::Accounts, id.clone()),
            })),
        }
        match &self.include_types {
            Some(only) => out.push(Chip {
                label: if only.is_empty() {
                    "No account types".into()
                } else {
                    format!(
                        "Only {} accounts",
                        joined(&only.iter().map(|t| kind(t)).collect::<Vec<_>>())
                    )
                },
                remove: Remove::Only(Which::Types),
            }),
            None => out.extend(self.exclude_types.iter().map(|t| Chip {
                label: format!("Without {} accounts", kind(t)),
                remove: Remove::Excluded(Which::Types, t.clone()),
            })),
        }
        out
    }

    /// Take a chip's filter away.
    pub fn remove(&mut self, remove: &Remove) {
        match remove {
            Remove::Excluded(which, key) => self.lists_mut(*which).1.retain(|k| k != key),
            Remove::Only(which) => *self.lists_mut(*which).0 = None,
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Accounts: the view
// ---------------------------------------------------------------------------------------------

/// What the accounts filter tells its page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AccountsFilterEvent {
    Changed(AccountFilter),
}

/// The Accounts button, its list and the applied chips. See the module's doc comment.
pub struct AccountsFilter {
    id: &'static str,
    filter: AccountFilter,
    accounts: Vec<Account>,
    open: bool,
    /// The list shows account types (Whole types…) instead of accounts.
    types: bool,
}

impl EventEmitter<AccountsFilterEvent> for AccountsFilter {}

impl AccountsFilter {
    /// `id` prefixes every element id (`{id}-button`, `{id}-account-{account id}`, …).
    pub fn new(id: &'static str, _cx: &mut Context<Self>) -> Self {
        AccountsFilter {
            id,
            filter: AccountFilter::default(),
            accounts: Vec::new(),
            open: false,
            types: false,
        }
    }

    /// The accounts to list (from the page's `/accounts` read; [`Account::list`]).
    pub fn set_accounts(&mut self, accounts: Vec<Account>, cx: &mut Context<Self>) {
        if accounts != self.accounts {
            self.accounts = accounts;
            cx.notify();
        }
    }

    /// Set the filter from outside (a link, Back, a reset) without telling the page.
    pub fn set_filter(&mut self, filter: AccountFilter, cx: &mut Context<Self>) {
        self.filter = filter;
        cx.notify();
    }

    pub fn filter(&self) -> &AccountFilter {
        &self.filter
    }

    pub fn accounts(&self) -> &[Account] {
        &self.accounts
    }

    /// Whether the list is open.
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Open or close the list (a page command, the tests).
    pub fn set_open(&mut self, open: bool, cx: &mut Context<Self>) {
        self.open = open;
        if !open {
            self.types = false;
        }
        cx.notify();
    }

    fn keys(&self, which: Which) -> Vec<String> {
        match which {
            Which::Accounts => self.accounts.iter().map(|a| a.id.clone()).collect(),
            Which::Types => types().into_iter().map(String::from).collect(),
        }
    }

    fn apply(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut AccountFilter, &[String])) {
        let which = if self.types {
            Which::Types
        } else {
            Which::Accounts
        };
        let keys = self.keys(which);
        f(&mut self.filter, &keys);
        cx.emit(AccountsFilterEvent::Changed(self.filter.clone()));
        cx.notify();
    }

    /// Toggle one account or type, as its checkbox does.
    pub fn toggle(&mut self, which: Which, key: &str, cx: &mut Context<Self>) {
        self.filter.toggle(which, key);
        cx.emit(AccountsFilterEvent::Changed(self.filter.clone()));
        cx.notify();
    }

    /// Remove an applied chip's filter, as its ✕ does.
    pub fn remove(&mut self, remove: &Remove, cx: &mut Context<Self>) {
        self.filter.remove(remove);
        cx.emit(AccountsFilterEvent::Changed(self.filter.clone()));
        cx.notify();
    }

    /// Count every account again.
    pub fn reset(&mut self, cx: &mut Context<Self>) {
        self.filter = AccountFilter::default();
        cx.emit(AccountsFilterEvent::Changed(self.filter.clone()));
        cx.notify();
    }

    /// The list's groups: the sidebar's, in its order, then Other; empty groups left out.
    fn groups(&self) -> Vec<(&'static str, Vec<&Account>)> {
        let mut out: Vec<(&'static str, Vec<&Account>)> = GROUPS
            .iter()
            .map(|(_, label, _)| (*label, Vec::new()))
            .chain(std::iter::once(("Other", Vec::new())))
            .collect();
        for a in &self.accounts {
            let (_, label) = group_of(&a.account_type);
            if let Some(g) = out.iter_mut().find(|(l, _)| *l == label) {
                g.1.push(a);
            }
        }
        out.retain(|(_, list)| !list.is_empty());
        out
    }
}

/// A press handler that updates the filter entity.
fn on<V: 'static>(
    this: &WeakEntity<V>,
    f: impl Fn(&mut V, &mut Window, &mut Context<V>) + 'static,
) -> impl Fn(&mut Window, &mut App) + 'static {
    let this = this.clone();
    move |w, cx| {
        this.update(cx, |v, cx| f(v, w, cx)).ok();
    }
}

fn heading(label: &str, cx: &App) -> AnyElement {
    let t = tokens(cx);
    div()
        .id(SharedString::from(format!("filter-group-{label}")))
        .role(Role::Heading)
        .aria_label(SharedString::from(label.to_string()))
        .pt_2()
        .px_1()
        .text_xs()
        .text_color(hsla(t.text_secondary))
        .child(label.to_string())
        .into_any_element()
}

impl AccountsFilter {
    fn panel(&self, weak: &WeakEntity<Self>, cx: &App) -> AnyElement {
        let t = tokens(cx);
        let id = self.id;
        let which = if self.types {
            Which::Types
        } else {
            Which::Accounts
        };
        let mode = self.filter.mode(which);
        let w2 = weak.clone();
        let switch = controls::segmented(
            &format!("{id}-mode"),
            &[
                (Mode::AllExcept, "All except"),
                (Mode::OnlyThese, "Only these"),
            ],
            mode,
            std::rc::Rc::new(move |m, _, cx: &mut App| {
                w2.update(cx, |f, cx| {
                    f.apply(cx, |filter, keys| filter.set_mode(which, m, keys))
                })
                .ok();
            }),
        );
        let mut list = div()
            .id(SharedString::from(format!("{id}-list")))
            .role(Role::Group)
            .aria_label(if self.types {
                "Account types"
            } else {
                "Accounts"
            })
            .flex()
            .flex_col()
            .max_h(px(360.0))
            .overflow_y_scroll();
        let check = |key: String, label: String| {
            let on_now = self.filter.checked(which, &key);
            let el_id = SharedString::from(format!(
                "{id}-{}-{key}",
                if self.types { "type" } else { "account" }
            ));
            let k = key.clone();
            div().px_1().py(px(2.0)).child(
                Checkbox::new(el_id.clone())
                    .label(label)
                    .checked(on_now)
                    .tab_stop(true)
                    .debug_selector(move || el_id.to_string())
                    .on_press(on(weak, move |f, _, cx| f.toggle(which, &k, cx))),
            )
        };
        if self.types {
            for ty in types() {
                list = list.child(check(ty.to_string(), type_words(ty)));
            }
        } else if self.accounts.is_empty() {
            list = list.child(
                div()
                    .p_1()
                    .text_sm()
                    .text_color(hsla(t.text_secondary))
                    .child("Loading accounts…"),
            );
        } else {
            for (label, accounts) in self.groups() {
                list = list.child(heading(label, cx));
                for a in accounts {
                    list = list.child(check(a.id.clone(), a.label()));
                }
            }
        }
        let foot = div()
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .pt_2()
            .border_t_1()
            .border_color(hsla(t.border))
            .child(if self.types {
                controls::link(format!("{id}-accounts"), "Accounts…")
                    .on_press(on(weak, |f, _, cx| {
                        f.types = false;
                        cx.notify();
                    }))
                    .into_any_element()
            } else {
                controls::link(format!("{id}-types"), "Whole types…")
                    .on_press(on(weak, |f, _, cx| {
                        f.types = true;
                        cx.notify();
                    }))
                    .into_any_element()
            })
            .when(!self.filter.is_empty(), |d| {
                d.child(
                    controls::button(format!("{id}-reset"), "Reset", Kind::Quiet)
                        .on_press(on(weak, |f, _, cx| f.reset(cx))),
                )
            });
        div()
            .id(SharedString::from(format!("{id}-panel")))
            .debug_selector(move || format!("{id}-panel"))
            .role(Role::Dialog)
            .aria_label(if self.types {
                "Account types to count"
            } else {
                "Accounts to count"
            })
            .w(px(288.0))
            .flex()
            .flex_col()
            .gap_1()
            .text_sm()
            .child(switch)
            .child(
                div()
                    .px_1()
                    .text_xs()
                    .text_color(hsla(t.text_secondary))
                    .child(match (self.types, mode) {
                        (false, Mode::AllExcept) => "Every account counts but the unchecked.",
                        (false, Mode::OnlyThese) => "Only the checked accounts count.",
                        (true, Mode::AllExcept) => "Every type counts but the unchecked.",
                        (true, Mode::OnlyThese) => "Only accounts of the checked types count.",
                    }),
            )
            .child(list)
            .child(foot)
            .into_any_element()
    }
}

impl Render for AccountsFilter {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let id = self.id;
        let weak = cx.entity().downgrade();
        let label = self.filter.button_label(&self.accounts);
        let chips = self.filter.chips(&self.accounts);
        let filtered = !self.filter.is_empty();
        let open = self.open;
        let w_open = weak.clone();
        let w_panel = weak.clone();
        let button_id = format!("{id}-button");
        let mut row = div().flex().flex_wrap().items_center().gap_2().child(
            Popover::new(SharedString::from(format!("{id}-popover")))
                .open(open)
                .on_open_change(move |open, _, cx| {
                    w_open.update(cx, |f, cx| f.set_open(*open, cx)).ok();
                })
                .trigger(
                    controls::button(button_id, format!("{label} ▾"), Kind::Standard)
                        .accessibility_label(label.clone())
                        .selected(open || filtered)
                        .aria_expanded(open),
                )
                .content(move |_, _, cx| {
                    w_panel
                        .upgrade()
                        .map(|f| f.read(cx).panel(&w_panel, cx))
                        .unwrap_or_else(|| div().into_any_element())
                }),
        );
        for (i, chip) in chips.into_iter().enumerate() {
            let remove = chip.remove.clone();
            row = row.child(
                // A filter that is on looks on; pressing it takes it away (a push button).
                controls::button(
                    format!("{id}-chip-{i}"),
                    format!("{} ✕", chip.label),
                    Kind::Standard,
                )
                .rounded(gpui_component::button::ButtonRounded::Large)
                .selected(true)
                .accessibility_label(format!("Remove filter: {}", chip.label))
                .on_press(on(&weak, move |f, _, cx| f.remove(&remove, cx))),
            );
        }
        row
    }
}

// ---------------------------------------------------------------------------------------------
// Dates
// ---------------------------------------------------------------------------------------------

/// One of a date range's presets: its words and the days it sets (`YYYY-MM-DD`; none for an
/// open end).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Preset {
    pub label: SharedString,
    pub start: Option<String>,
    pub end: Option<String>,
}

/// A range: its first and last day, either open.
pub type Range = (Option<String>, Option<String>);

/// What the date range tells its page: the range applied, or none (Clear).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DateRangeEvent {
    Changed(Option<Range>),
}

/// The range in words: "December 1 to 24, 2026", "From Dec 1, 2026", "Through Dec 24, 2026".
pub fn range_words(range: &Range) -> String {
    match range {
        (Some(a), Some(b)) => values::period(a, b),
        (Some(a), None) => format!("From {}", values::date(a)),
        (None, Some(b)) => format!("Through {}", values::date(b)),
        (None, None) => String::new(),
    }
}

/// Check a range typed into the two fields: `both` asks for both ends.
pub fn check_range(start: Option<&str>, end: Option<&str>, both: bool) -> Result<Range, String> {
    match (start, end) {
        (None, None) => Err("Choose a start date, an end date or both.".into()),
        (None, _) | (_, None) if both => Err("Choose both a start and an end date.".into()),
        (Some(a), Some(b)) if a > b => {
            Err("The start date must be on or before the end date.".into())
        }
        (a, b) => Ok((a.map(String::from), b.map(String::from))),
    }
}

/// The date range button and its panel. See the module's doc comment.
pub struct DateRange {
    id: &'static str,
    empty: SharedString,
    presets: Vec<Preset>,
    both: bool,
    start: Entity<DateField>,
    end: Entity<DateField>,
    value: Option<Range>,
    /// What the fields start from when no range is applied (Spending's current period).
    suggested: Option<Range>,
    open: bool,
    error: Option<String>,
}

impl EventEmitter<DateRangeEvent> for DateRange {}

impl DateRange {
    /// `empty` is the button's words with no range ("Any date", "Custom dates"); `presets` the
    /// page's (Spending keeps its own in its segmented control and passes none); `today` the
    /// ledger's day.
    pub fn new(
        id: &'static str,
        empty: impl Into<SharedString>,
        presets: Vec<Preset>,
        today: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let start = cx.new(|cx| {
            let mut f = DateField::new("From", None, today, window, cx);
            f.placeholder("Start date", window, cx);
            f
        });
        let end = cx.new(|cx| {
            let mut f = DateField::new("To", None, today, window, cx);
            f.placeholder("End date", window, cx);
            f
        });
        for field in [&start, &end] {
            cx.subscribe(field, |this: &mut Self, _, _: &DateFieldEvent, cx| {
                this.error = None;
                cx.notify();
            })
            .detach();
        }
        DateRange {
            id,
            empty: empty.into(),
            presets,
            both: false,
            start,
            end,
            value: None,
            suggested: None,
            open: false,
            error: None,
        }
    }

    /// What the fields start from while no range is applied (the period the page shows).
    pub fn suggest(&mut self, range: Option<Range>) {
        self.suggested = range;
    }

    /// Ask for both ends (Spending's custom period).
    pub fn both_ends(mut self) -> Self {
        self.both = true;
        self
    }

    /// Change the presets (a new ledger day).
    pub fn set_presets(&mut self, presets: Vec<Preset>, cx: &mut Context<Self>) {
        self.presets = presets;
        cx.notify();
    }

    pub fn value(&self) -> Option<&Range> {
        self.value.as_ref()
    }

    /// Set the range from outside (a link, Back, a preset chosen elsewhere) without telling
    /// the page.
    pub fn set_value(&mut self, value: Option<Range>, window: &mut Window, cx: &mut Context<Self>) {
        let (a, b) = value.clone().unwrap_or_default();
        self.start.update(cx, |f, cx| f.set_quietly(a, window, cx));
        self.end.update(cx, |f, cx| f.set_quietly(b, window, cx));
        self.value = value;
        self.error = None;
        cx.notify();
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn set_open(&mut self, open: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.open = open;
        if open {
            // The fields start from what is applied, else what the page suggests.
            let (a, b) = self
                .value
                .clone()
                .or_else(|| self.suggested.clone())
                .unwrap_or_default();
            self.start.update(cx, |f, cx| f.set_quietly(a, window, cx));
            self.end.update(cx, |f, cx| f.set_quietly(b, window, cx));
            self.error = None;
        }
        cx.notify();
    }

    /// Apply what the two fields hold.
    pub fn apply(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let start = self.start.read(cx).current(cx);
        let end = self.end.read(cx).current(cx);
        let checked = match (start, end) {
            (Err(e), _) | (_, Err(e)) => Err(e),
            (Ok(a), Ok(b)) => check_range(a.as_deref(), b.as_deref(), self.both),
        };
        match checked {
            Ok(range) => self.choose(Some(range), window, cx),
            Err(e) => {
                self.error = Some(e);
                cx.notify();
            }
        }
    }

    /// Set a range (a preset, Apply) or none (Clear), close the panel and tell the page.
    pub fn choose(&mut self, range: Option<Range>, window: &mut Window, cx: &mut Context<Self>) {
        self.set_value(range.clone(), window, cx);
        self.open = false;
        cx.emit(DateRangeEvent::Changed(range));
        cx.notify();
    }

    fn panel(&self, weak: &WeakEntity<Self>, cx: &App) -> AnyElement {
        let t = tokens(cx);
        let id = self.id;
        let mut presets = div().flex().flex_col();
        for (i, p) in self.presets.iter().enumerate() {
            let range = (p.start.clone(), p.end.clone());
            let on_now = self.value.as_ref() == Some(&range);
            presets = presets.child(
                // A list of ranges reads down its left edge; a button centres its own label.
                controls::styled(
                    Button::new(SharedString::from(format!("{id}-preset-{i}")))
                        .debug_selector(move || format!("{id}-preset-{i}"))
                        .accessibility_label(p.label.clone())
                        .with_size(gpui_component::Size::Small)
                        .child(div().w_full().text_left().child(p.label.clone())),
                    Kind::Quiet,
                )
                .selected(on_now)
                .toggled(on_now)
                .on_press(on(weak, move |d, w, cx| {
                    d.choose(Some(range.clone()), w, cx)
                })),
            );
        }
        let field = |label: &str, el: Entity<DateField>| {
            let name = format!("{id}-{}", label.to_lowercase());
            div()
                .debug_selector(move || name.clone())
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .text_xs()
                        .text_color(hsla(t.text_secondary))
                        .child(label.to_string()),
                )
                .child(el)
        };
        let apply = controls::button(format!("{id}-apply"), "Apply", Kind::Main)
            .on_press(on(weak, |d, w, cx| d.apply(w, cx)))
            .into_any_element();
        let clear = if self.value.is_some() {
            controls::button(format!("{id}-clear"), "Clear", Kind::Standard)
                .on_press(on(weak, |d, w, cx| d.choose(None, w, cx)))
                .into_any_element()
        } else {
            controls::button(format!("{id}-cancel"), "Cancel", Kind::Standard)
                .on_press(on(weak, |d, w, cx| d.set_open(false, w, cx)))
                .into_any_element()
        };
        div()
            .id(SharedString::from(format!("{id}-panel")))
            .debug_selector(move || format!("{id}-panel"))
            .role(Role::Dialog)
            .aria_label("Dates")
            .w(px(288.0))
            .flex()
            .flex_col()
            .gap_2()
            .text_sm()
            .when(!self.presets.is_empty(), |d| {
                d.child(presets).child(div().h(px(1.0)).bg(hsla(t.border)))
            })
            .child(field("From", self.start.clone()))
            .child(field("To", self.end.clone()))
            .when_some(self.error.clone(), |d, e| {
                d.child(
                    div()
                        .id(SharedString::from(format!("{id}-error")))
                        .role(Role::Alert)
                        .aria_label(e.clone())
                        .text_xs()
                        .text_color(hsla(t.negative))
                        .child(e),
                )
            })
            .child(crate::kit::dialog::buttons(Some(apply), clear))
            .into_any_element()
    }
}

impl Render for DateRange {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let id = self.id;
        let weak = cx.entity().downgrade();
        let label = match &self.value {
            Some(r) => range_words(r),
            None => self.empty.to_string(),
        };
        let chosen = self.value.is_some();
        let open = self.open;
        let (w_open, w_panel) = (weak.clone(), weak);
        Popover::new(SharedString::from(format!("{id}-popover")))
            .open(open)
            .on_open_change(move |open, w, cx| {
                w_open.update(cx, |d, cx| d.set_open(*open, w, cx)).ok();
            })
            .trigger(
                controls::button(format!("{id}-button"), format!("{label} ▾"), Kind::Standard)
                    .accessibility_label(if chosen {
                        format!("Dates: {label}")
                    } else {
                        label.clone()
                    })
                    .selected(open || chosen)
                    .aria_expanded(open),
            )
            .content(move |_, _, cx| {
                w_panel
                    .upgrade()
                    .map(|d| d.read(cx).panel(&w_panel, cx))
                    .unwrap_or_else(|| div().into_any_element())
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn acct(id: &str, name: &str, ty: &str) -> Account {
        Account {
            id: id.into(),
            name: name.into(),
            account_type: ty.into(),
            closed: false,
        }
    }

    fn accounts() -> Vec<Account> {
        vec![
            acct("chk", "Checking", "checking"),
            acct("sav", "Savings", "savings"),
            acct("card", "Example Card", "credit_card"),
            acct("home", "Home", "property"),
            acct("mort", "Mortgage", "loan"),
        ]
    }

    fn ids(a: &[Account]) -> Vec<String> {
        a.iter().map(|a| a.id.clone()).collect()
    }

    #[test]
    fn all_except_leaves_out_the_unchecked() {
        let a = accounts();
        let mut f = AccountFilter::default();
        assert_eq!(f.button_label(&a), "Accounts");
        f.toggle(Which::Accounts, "mort");
        f.toggle(Which::Accounts, "home");
        assert!(!f.checked(Which::Accounts, "mort"));
        assert!(f.checked(Which::Accounts, "chk"));
        assert_eq!(f.button_label(&a), "Accounts · 2 left out");
        assert_eq!(
            f.pairs(),
            vec![
                ("exclude_accounts".into(), "mort".into()),
                ("exclude_accounts".into(), "home".into())
            ]
        );
        let labels: Vec<_> = f.chips(&a).into_iter().map(|c| c.label).collect();
        assert_eq!(labels, ["Without Mortgage", "Without Home"]);
        f.remove(&Remove::Excluded(Which::Accounts, "mort".into()));
        assert_eq!(f.button_label(&a), "Accounts · 1 left out");
    }

    #[test]
    fn switching_mode_keeps_what_is_checked() {
        let a = accounts();
        let mut f = AccountFilter::default();
        f.toggle(Which::Accounts, "mort");
        f.set_mode(Which::Accounts, Mode::OnlyThese, &ids(&a));
        assert_eq!(f.mode(Which::Accounts), Mode::OnlyThese);
        assert!(f.checked(Which::Accounts, "chk"));
        assert!(!f.checked(Which::Accounts, "mort"));
        assert_eq!(f.left_out(&a), 1);
        assert_eq!(f.chips(&a)[0].label, "Only 4 accounts");
        f.toggle(Which::Accounts, "home");
        f.toggle(Which::Accounts, "card");
        assert_eq!(f.chips(&a)[0].label, "Only Checking and Savings");
        f.set_mode(Which::Accounts, Mode::AllExcept, &ids(&a));
        assert_eq!(f.left_out(&a), 3);
        assert_eq!(f.mode(Which::Accounts), Mode::AllExcept);
    }

    #[test]
    fn an_empty_only_list_counts_nothing_and_sends_a_blank() {
        let a = accounts();
        let mut f = AccountFilter::default();
        f.set_mode(Which::Accounts, Mode::OnlyThese, &[]);
        assert_eq!(f.pairs(), vec![("include_accounts".into(), String::new())]);
        assert_eq!(f.button_label(&a), "Accounts · none counted");
        assert_eq!(f.chips(&a)[0].label, "No accounts");
    }

    #[test]
    fn types_have_their_own_switch_and_words() {
        let a = accounts();
        let mut f = AccountFilter::default();
        f.toggle(Which::Types, "loan");
        assert_eq!(f.left_out(&a), 1);
        assert_eq!(f.chips(&a)[0].label, "Without loan accounts");
        let all: Vec<String> = types().into_iter().map(String::from).collect();
        f.set_mode(Which::Types, Mode::OnlyThese, &all);
        f.set_mode(Which::Types, Mode::AllExcept, &all);
        assert_eq!(
            f.pairs(),
            vec![("exclude_account_types".into(), "loan".into())]
        );
        let mut g = AccountFilter::default();
        g.set_mode(Which::Types, Mode::OnlyThese, &all);
        for t in types() {
            if t != "checking" && t != "credit_card" {
                g.toggle(Which::Types, t);
            }
        }
        assert_eq!(
            g.chips(&a)[0].label,
            "Only checking and credit card accounts"
        );
        assert_eq!(g.left_out(&a), 3);
    }

    #[test]
    fn links_read_back_and_both_lists_become_a_smaller_only_list() {
        let f = AccountFilter::from_pairs([
            ("include_accounts", "chk"),
            ("include_accounts", "sav"),
            ("exclude_accounts", "sav"),
            ("start", "2026-12-01"),
        ]);
        assert_eq!(f.mode(Which::Accounts), Mode::OnlyThese);
        assert_eq!(f.pairs(), vec![("include_accounts".into(), "chk".into())]);
        let blank = AccountFilter::from_pairs([("include_account_types", "")]);
        assert_eq!(
            blank.pairs(),
            vec![("include_account_types".into(), String::new())]
        );
        let round = AccountFilter::from_pairs(
            f.pairs()
                .iter()
                .map(|(k, v)| (k.as_str(), v.as_str()))
                .collect::<Vec<_>>(),
        );
        assert_eq!(round, f);
    }

    #[test]
    fn the_accounts_read_skips_virtual_accounts_and_marks_closed_ones() {
        let body = serde_json::json!([
            {"id": "a", "name": "Checking", "type": "checking", "closed_at": null},
            {"id": "b", "name": "Old Savings", "type": "savings", "closed_at": "2025-01-01"},
            {"id": "c", "name": "Opening balances", "type": "equity", "is_virtual": true}
        ]);
        let list = Account::list(&body);
        assert_eq!(list.len(), 2);
        assert_eq!(list[1].label(), "Old Savings (closed)");
    }

    #[test]
    fn ranges_in_words_and_checks() {
        let r = (Some("2026-12-01".into()), Some("2026-12-24".into()));
        assert_eq!(range_words(&r), "December 1 to 24, 2026");
        assert_eq!(
            range_words(&(Some("2026-12-01".into()), None)),
            "From Dec 1, 2026"
        );
        assert_eq!(
            range_words(&(None, Some("2026-12-24".into()))),
            "Through Dec 24, 2026"
        );
        assert!(check_range(Some("2026-12-24"), Some("2026-12-01"), false).is_err());
        assert!(check_range(Some("2026-12-01"), None, true).is_err());
        assert!(check_range(Some("2026-12-01"), None, false).is_ok());
        assert!(check_range(None, None, false).is_err());
    }
}
