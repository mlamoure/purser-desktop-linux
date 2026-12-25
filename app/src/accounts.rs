//! The Accounts list (issue #12) without the UI: the web app's Accounts page (server
//! `frontend/src/pages/Accounts.tsx` and `GroupedAccountsTable`, detailed variant) as data.
//!
//! - **Rows.** Every account by name with its icon, its ledger path as a quiet second line, its
//!   type in words ("Asset · Car" for a hand-valued asset) with hidden and closed badges, and
//!   its balance in its own currency.
//! - **Groups.** The sidebar's groups in their order (Banking, Credit cards, Investments,
//!   Property, Loans, then Other), each with its count and the exact decimal sum of the rows
//!   shown, or "Mixed currencies". Investments, when its accounts span more than one group, has
//!   sub-groups Brokerage, Retirement and Other with their own subtotals (server #1343,
//!   decisions 321 and 336). A group folds to its header; the page remembers which.
//! - **Favorites** (server #1580, decision 428) come first in their group or sub-group, by name,
//!   each with a small star before its name ([`favorites_first`]).
//! - **Show hidden / Show closed** read those accounts too; each lands in its own type's group.
//! - **Sync now**, when a connection that is not removed exists: one `POST /connections/sync`
//!   and a line saying what came in (server #1203).
//! - **Live balances.** The page subscribes to its read; a row whose shown values changed
//!   glows with its previous balance struck through (DESIGN.md §4).

use crate::live::protocol::Changed;
use crate::model::{ApiAccount, GROUPS, group_of, sum_decimal};
use crate::money::Amount;
use serde::Deserialize;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Investments' sub-groups in display order (server `INVESTMENT_GROUP_LABELS`).
pub const INVESTMENT_GROUPS: &[(&str, &str)] = &[
    ("brokerage", "Brokerage"),
    ("retirement", "Retirement"),
    ("other", "Other"),
];

/// What the page says when the server has no accounts (the web's `NO_ACCOUNTS`).
pub const NO_ACCOUNTS: &str = "No accounts yet — connect a feed or create accounts via the API.";

/// One row of the list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccountRow {
    pub id: String,
    pub name: String,
    pub account_type: String,
    pub path: String,
    /// The balance as the server sent it, a decimal string.
    pub balance: Option<String>,
    pub currency: String,
    pub hidden: bool,
    pub closed: bool,
    pub asset_kind: Option<String>,
    pub investment_group: Option<String>,
    /// One of the household's favorites: first in its group, a star before its name.
    pub favorite: bool,
}

impl From<ApiAccount> for AccountRow {
    fn from(a: ApiAccount) -> Self {
        AccountRow {
            id: a.id,
            name: a.name,
            account_type: a.account_type,
            path: a.path,
            balance: a.balance,
            currency: a.currency,
            hidden: a.hidden_at.is_some(),
            closed: a.closed_at.is_some(),
            asset_kind: a.asset.and_then(|x| x.kind),
            investment_group: a.investment_group,
            favorite: a.favorite_at.is_some(),
        }
    }
}

/// A sidebar account as a row, for the shared grouping ([`crate::model::group_accounts`]).
impl From<&crate::model::AccountSummary> for AccountRow {
    fn from(a: &crate::model::AccountSummary) -> Self {
        AccountRow {
            id: a.id.clone(),
            name: a.name.clone(),
            account_type: a.account_type.clone(),
            path: String::new(),
            balance: a.balance.clone(),
            currency: a.currency.clone(),
            hidden: false,
            closed: false,
            asset_kind: None,
            investment_group: a.investment_group.clone(),
            favorite: a.favorite,
        }
    }
}

/// Which icon an account of `account_type` (and a hand-valued asset of `asset_kind`) shows: the
/// web's `accountIconFor`; the Accounts list and the account page's header (purser#1489).
pub fn icon_for(account_type: &str, asset_kind: Option<&str>) -> AccountIcon {
    use AccountIcon as I;
    match account_type {
        "checking" => I::Landmark,
        "savings" => I::PiggyBank,
        "cash" => I::Banknote,
        "credit_card" => I::CreditCard,
        "brokerage" => I::ChartLine,
        "loan" => I::HandCoins,
        "property" => match asset_kind.unwrap_or("other") {
            "house" => I::House,
            "land" => I::LandPlot,
            "car" => I::Car,
            "boat" => I::Sailboat,
            "rv" => I::Caravan,
            "jewelry" => I::Gem,
            "art" => I::Palette,
            "equipment" => I::Wrench,
            _ => I::Package,
        },
        _ => I::Wallet,
    }
}

/// An account type in words (server `ACCOUNT_TYPE_LABELS`); an unknown type is humanized.
pub fn type_words(account_type: &str) -> String {
    match account_type {
        "checking" => "Checking".into(),
        "savings" => "Savings".into(),
        "cash" => "Cash".into(),
        "credit_card" => "Credit card".into(),
        "brokerage" => "Brokerage".into(),
        "property" => "Asset".into(),
        "loan" => "Loan".into(),
        "category_expense" => "Expense category".into(),
        "category_income" => "Income category".into(),
        "equity" => "Equity".into(),
        "" => "—".into(),
        other => humanize(other),
    }
}

/// A hand-valued asset's kind in words (server `ASSET_KIND_LABELS`); missing or unknown is
/// "Other".
pub fn asset_kind_words(kind: Option<&str>) -> &'static str {
    match kind.unwrap_or("other") {
        "house" => "House",
        "land" => "Land",
        "car" => "Car",
        "boat" => "Boat",
        "rv" => "RV",
        "jewelry" => "Jewelry",
        "art" => "Art & collectibles",
        "equipment" => "Equipment",
        _ => "Other",
    }
}

/// `credit_card` → `Credit card`, as the web's `humanize`.
fn humanize(s: &str) -> String {
    let words = s.replace('_', " ");
    let mut c = words.chars();
    match c.next() {
        Some(f) => f.to_uppercase().chain(c).collect(),
        None => String::new(),
    }
}

/// Which icon an account shows (the web's `accountIconFor`): Lucide names, drawn by the page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AccountIcon {
    Landmark,
    PiggyBank,
    Banknote,
    CreditCard,
    ChartLine,
    HandCoins,
    House,
    LandPlot,
    Car,
    Sailboat,
    Caravan,
    Gem,
    Palette,
    Wrench,
    Package,
    Wallet,
}

impl AccountRow {
    pub fn amount(&self) -> Option<Amount> {
        self.balance.as_deref().and_then(Amount::parse)
    }

    /// The balance in the account's currency, `-$380.00`; `None` when the server sent none.
    pub fn balance_display(&self) -> Option<String> {
        self.amount().map(|a| a.display_in(&self.currency))
    }

    pub fn is_negative(&self) -> bool {
        self.amount().is_some_and(|a| a.is_negative())
    }

    /// The Type column's badge: "Credit card", "Asset · Car".
    pub fn type_label(&self) -> String {
        if self.account_type == "property" {
            format!(
                "{} · {}",
                type_words(&self.account_type),
                asset_kind_words(self.asset_kind.as_deref())
            )
        } else {
            type_words(&self.account_type)
        }
    }

    /// The badges after the type: `hidden`, `closed`.
    pub fn badges(&self) -> Vec<&'static str> {
        let mut b = Vec::new();
        if self.hidden {
            b.push("hidden");
        }
        if self.closed {
            b.push("closed");
        }
        b
    }

    pub fn icon(&self) -> AccountIcon {
        icon_for(&self.account_type, self.asset_kind.as_deref())
    }

    /// What a screen reader hears: "Rewards Card, Credit card, hidden, minus $380.00"; a favorite
    /// starts with "Favorite, ".
    pub fn accessible_label(&self) -> String {
        let mut parts = vec![favorite_name(self.favorite, &self.name), self.type_label()];
        parts.extend(self.badges().into_iter().map(String::from));
        if let Some(a) = self.amount() {
            parts.push(a.spoken_in(&self.currency));
        }
        parts.join(", ")
    }

    /// The investment sub-group an account sits in; a brokerage account the server sent none
    /// for is Brokerage, as on the web.
    fn investment_group(&self) -> &str {
        self.investment_group.as_deref().unwrap_or("brokerage")
    }
}

/// A sum of rows: exact, in their currency, or `None` when they mix currencies (adding dollars
/// to euros would be a number nobody holds).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Subtotal {
    pub amount: Option<String>,
    pub currency: String,
}

impl Subtotal {
    fn of(rows: &[AccountRow]) -> Self {
        let currencies: BTreeSet<String> = rows
            .iter()
            .map(|a| a.currency.trim().to_uppercase())
            .collect();
        let amount = (currencies.len() <= 1)
            .then(|| sum_decimal(rows.iter().filter_map(|a| a.balance.as_deref())))
            .flatten();
        Subtotal {
            amount,
            currency: rows
                .first()
                .map(|a| a.currency.clone())
                .unwrap_or_else(|| "USD".into()),
        }
    }

    /// `$2,000.75`, or "Mixed currencies".
    pub fn display(&self) -> String {
        match self.amount.as_deref().and_then(Amount::parse) {
            Some(a) => a.display_in(&self.currency),
            None => "Mixed currencies".into(),
        }
    }

    pub fn spoken(&self) -> String {
        match self.amount.as_deref().and_then(Amount::parse) {
            Some(a) => a.spoken_in(&self.currency),
            None => "Mixed currencies".into(),
        }
    }
}

/// Investment accounts under one of their groups.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Subgroup {
    pub key: &'static str,
    pub label: &'static str,
    pub rows: Vec<AccountRow>,
    pub subtotal: Subtotal,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Group {
    pub key: &'static str,
    pub label: &'static str,
    /// The rows, in the order given; Investments' follow its sub-groups' order when it has them.
    pub rows: Vec<AccountRow>,
    pub subtotal: Subtotal,
    /// Investments only, when its accounts span more than one group; empty otherwise.
    pub subgroups: Vec<Subgroup>,
}

/// Investment accounts by their group, empty groups dropped; none when they all sit in one,
/// which then needs no sub-heading.
fn investment_subgroups(members: &[AccountRow]) -> Vec<Subgroup> {
    let groups: Vec<Subgroup> = INVESTMENT_GROUPS
        .iter()
        .map(|(key, label)| {
            let rows: Vec<AccountRow> = members
                .iter()
                .filter(|a| a.investment_group() == *key)
                .cloned()
                .collect();
            Subgroup {
                key,
                label,
                subtotal: Subtotal::of(&rows),
                rows,
            }
        })
        .filter(|g| !g.rows.is_empty())
        .collect();
    if groups.len() > 1 { groups } else { Vec::new() }
}

/// An account's name as a screen reader hears it in a list: "Favorite, " before a favorite's.
pub fn favorite_name(favorite: bool, name: &str) -> String {
    if favorite {
        format!("Favorite, {name}")
    } else {
        name.to_string()
    }
}

/// The household's favorites by name, ignoring case, then the rest as they came (the web's
/// `favoritesFirst`, server decision 428). `favorite` gives a favorite's name, `None` for the
/// rest. Only the lists that show accounts by group use it: a list an account is picked from
/// keeps the server's order.
pub fn favorites_first<T: Clone>(rows: &[T], favorite: impl Fn(&T) -> Option<&str>) -> Vec<T> {
    let (mut first, rest): (Vec<T>, Vec<T>) =
        rows.iter().cloned().partition(|r| favorite(r).is_some());
    first.sort_by_cached_key(|r| favorite(r).unwrap_or_default().to_lowercase());
    first.extend(rest);
    first
}

/// The rows in the web's groups (`groupAccounts`), in display order, empty groups dropped.
/// Every row lands in exactly one group, keeping its place among the rows given.
pub fn group_rows(rows: &[AccountRow]) -> Vec<Group> {
    GROUPS
        .iter()
        .map(|(k, l, _)| (*k, *l))
        .chain([("other", "Other")])
        .filter_map(|(key, label)| {
            let members: Vec<AccountRow> = rows
                .iter()
                .filter(|a| group_of(&a.account_type).0 == key)
                .cloned()
                .collect();
            if members.is_empty() {
                return None;
            }
            let subgroups = if key == "investments" {
                investment_subgroups(&members)
            } else {
                Vec::new()
            };
            let subtotal = Subtotal::of(&members);
            let rows = if subgroups.is_empty() {
                members
            } else {
                subgroups.iter().flat_map(|g| g.rows.clone()).collect()
            };
            Some(Group {
                key,
                label,
                rows,
                subtotal,
                subgroups,
            })
        })
        .collect()
}

/// The Accounts list's groups: [`group_rows`] with each group's and sub-group's favorites first.
pub fn listed_groups(rows: &[AccountRow]) -> Vec<Group> {
    group_rows(&favorites_first(rows, |r| {
        r.favorite.then_some(r.name.as_str())
    }))
}

/// One entry of the page's list: the keyboard moves over these, in this order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Item {
    /// A group's header (Enter folds or unfolds it).
    Group { group: usize },
    /// An investment sub-group's heading and subtotal.
    Subgroup { group: usize, subgroup: usize },
    /// An account (Enter opens its page).
    Account { group: usize, row: usize },
}

/// The list's entries; a folded group shows only its header.
pub fn items(groups: &[Group], collapsed: &HashSet<String>) -> Vec<Item> {
    let mut out = Vec::new();
    for (gi, g) in groups.iter().enumerate() {
        out.push(Item::Group { group: gi });
        if collapsed.contains(g.key) {
            continue;
        }
        if g.subgroups.is_empty() {
            out.extend((0..g.rows.len()).map(|row| Item::Account { group: gi, row }));
        } else {
            let mut row = 0;
            for (si, s) in g.subgroups.iter().enumerate() {
                out.push(Item::Subgroup {
                    group: gi,
                    subgroup: si,
                });
                for _ in &s.rows {
                    out.push(Item::Account { group: gi, row });
                    row += 1;
                }
            }
        }
    }
    out
}

/// A group header as a screen reader hears it: "Banking, 2 accounts, $2,000.75, expanded".
pub fn group_label(g: &Group, open: bool) -> String {
    let n = g.rows.len();
    format!(
        "{}, {n} {}, {}, {}",
        g.label,
        if n == 1 { "account" } else { "accounts" },
        g.subtotal.spoken(),
        if open { "expanded" } else { "collapsed" }
    )
}

/// A sub-group heading as a screen reader hears it: "Investments, Retirement, $61,250.75".
pub fn subgroup_label(g: &Group, s: &Subgroup) -> String {
    format!("{}, {}, {}", g.label, s.label, s.subtotal.spoken())
}

/// The account query the page reads and subscribes to (the web's `useAccounts`).
pub fn query_pairs(show_hidden: bool, show_closed: bool) -> [(&'static str, &'static str); 3] {
    let b = |v: bool| if v { "true" } else { "false" };
    [
        ("include_balances", "true"),
        ("include_hidden", b(show_hidden)),
        ("include_closed", b(show_closed)),
    ]
}

/// `/accounts?include_balances=true&include_hidden=…&include_closed=…`.
pub fn read_path(show_hidden: bool, show_closed: bool) -> String {
    let q: Vec<String> = query_pairs(show_hidden, show_closed)
        .iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect();
    format!("/accounts?{}", q.join("&"))
}

// ---- remembered folds ---------------------------------------------------------------------------

/// The groups this page folded, kept between runs in the config directory (the web keeps them
/// per browser under `purser.accounts.collapsedGroups`). A missing or unreadable file means
/// every group starts open.
pub fn load_collapsed(dir: &Path) -> HashSet<String> {
    #[derive(Deserialize)]
    struct File {
        #[serde(default)]
        collapsed_groups: Vec<String>,
    }
    std::fs::read_to_string(collapsed_path(dir))
        .ok()
        .and_then(|t| toml::from_str::<File>(&t).ok())
        .map(|f| f.collapsed_groups.into_iter().collect())
        .unwrap_or_default()
}

/// Remember the folded groups (written atomically). A failure keeps them for this run only.
pub fn save_collapsed(dir: &Path, collapsed: &HashSet<String>) -> std::io::Result<()> {
    let mut keys: Vec<&String> = collapsed.iter().collect();
    keys.sort();
    let text = toml::to_string(&serde_json::json!({ "collapsed_groups": keys }))
        .map_err(std::io::Error::other)?;
    std::fs::create_dir_all(dir)?;
    let tmp = dir.join("accounts-list.toml.tmp");
    std::fs::write(&tmp, text)?;
    std::fs::rename(tmp, collapsed_path(dir))
}

fn collapsed_path(dir: &Path) -> PathBuf {
    dir.join("accounts-list.toml")
}

// ---- Sync now -------------------------------------------------------------------------------------

/// One item of `GET /connections` (`HealthOut`), the fields Sync now uses.
#[derive(Clone, Debug, Deserialize)]
pub struct ApiConnection {
    pub id: String,
    pub provider: String,
    pub status: String,
    #[serde(default)]
    pub next_fetch_at: Option<String>,
    /// When the connection last fetched (the Overview's bank feed line; the account page's
    /// "synced 2 hours ago").
    #[serde(default)]
    pub last_fetch_at: Option<String>,
}

impl ApiConnection {
    /// A connection a sync can reach: every one that is not removed (server decision 207).
    pub fn is_live(&self) -> bool {
        self.status != "disabled"
    }
}

/// A connection provider's name (the web's `providerName`).
pub fn provider_name(provider: &str) -> String {
    match provider {
        "simplefin" => "SimpleFIN".into(),
        "plaid" => "Plaid".into(),
        other => other.into(),
    }
}

/// Seconds since the Unix epoch of an RFC 3339 timestamp (`2026-12-14T15:00:00Z`,
/// `…+01:00`, fractional seconds allowed).
pub fn parse_timestamp(s: &str) -> Option<i64> {
    let s = s.trim();
    let (date, rest) = s.split_once(['T', 't', ' '])?;
    let mut d = date.splitn(3, '-');
    let y: i64 = d.next()?.parse().ok()?;
    let m: i64 = d.next()?.parse().ok()?;
    let day: i64 = d.next()?.parse().ok()?;
    let (time, offset) = rest.split_at(rest.find(['Z', 'z', '+', '-'])?);
    let mut t = time.splitn(3, ':');
    let h: i64 = t.next()?.parse().ok()?;
    let min: i64 = t.next()?.parse().ok()?;
    let sec: i64 = t
        .next()
        .map(|x| x.split('.').next().unwrap_or("0"))
        .unwrap_or("0")
        .parse()
        .ok()?;
    // `Z`, or `±hh:mm` / `±hhmm`.
    let offset_secs = match offset {
        "Z" | "z" => 0,
        o => {
            let sign = if o.starts_with('-') { -1 } else { 1 };
            let digits: String = o[1..].chars().filter(|c| *c != ':').collect();
            if digits.len() != 4 || !digits.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            let (oh, om) = digits.split_at(2);
            sign * (oh.parse::<i64>().ok()? * 3600 + om.parse::<i64>().ok()? * 60)
        }
    };
    if !(1..=12).contains(&m) || !(1..=31).contains(&day) {
        return None;
    }
    // Days from the civil date (Howard Hinnant's algorithm).
    let y2 = if m <= 2 { y - 1 } else { y };
    let era = y2.div_euclid(400);
    let yoe = y2 - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some(days * 86_400 + h * 3600 + min * 60 + sec - offset_secs)
}

/// When the day's requests are used on every connection a sync would reach, the earliest
/// moment one is available again (Unix seconds); `None` while any has requests left.
pub fn next_request(connections: &[ApiConnection], now: i64) -> Option<i64> {
    let mut earliest: Option<i64> = None;
    for c in connections {
        let at = c.next_fetch_at.as_deref().and_then(parse_timestamp)?;
        if at <= now {
            return None;
        }
        earliest = Some(earliest.map_or(at, |e| e.min(at)));
    }
    earliest
}

/// "in 3 hours", "in 2 hours 5 minutes", "in 1 minute", "in less than a minute".
pub fn wait_words(seconds: i64) -> String {
    let minutes = (seconds + 59) / 60;
    let (h, m) = (minutes / 60, minutes % 60);
    let unit = |n: i64, one: &str, many: &str| format!("{n} {}", if n == 1 { one } else { many });
    match (h, m) {
        (0, 0) => "in less than a minute".into(),
        (0, m) => format!("in {}", unit(m, "minute", "minutes")),
        (h, 0) => format!("in {}", unit(h, "hour", "hours")),
        (h, m) => format!(
            "in {} {}",
            unit(h, "hour", "hours"),
            unit(m, "minute", "minutes")
        ),
    }
}

/// An instant as the web shows a timestamp (en-US, `formatTimestamp`): "Dec 14, 2026, 3:00 PM",
/// in `zone`.
pub fn clock_words<Tz: chrono::TimeZone>(unix: i64, zone: &Tz) -> Option<String>
where
    Tz::Offset: std::fmt::Display,
{
    let t = chrono::DateTime::from_timestamp(unix, 0)?.with_timezone(zone);
    Some(t.format("%b %-d, %Y, %-I:%M %p").to_string())
}

/// [`clock_words`] in the desktop's own time zone (`TZ`, else `/etc/localtime`, which the
/// Flatpak runtime exposes from the host); `None` when neither is there to read.
pub fn local_clock_words(unix: i64) -> Option<String> {
    let tz_set = std::env::var_os("TZ").is_some_and(|v| !v.is_empty());
    if !tz_set && !Path::new("/etc/localtime").exists() {
        return None;
    }
    clock_words(unix, &chrono::Local)
}

/// Sync now's switched-off reason once the day's requests are used: the clock time of the next
/// request as the web gives it, or, when the local zone cannot be read, the wait (L30).
pub fn limit_words(next: i64, now: i64, clock: Option<String>) -> String {
    let when = clock.unwrap_or_else(|| wait_words(next - now));
    format!("Today's requests are used. Next request available {when}.")
}

/// One account in a sync's answer.
#[derive(Clone, Debug, Default, Deserialize)]
pub struct SyncAccount {
    pub account_id: String,
    #[serde(default)]
    pub imported: i64,
}

/// One error a provider reported with a fetch.
#[derive(Clone, Debug, Default, Deserialize)]
pub struct SyncIssue {
    #[serde(default)]
    pub msg: String,
}

/// One connection's sync in `POST /connections/sync` (`ConnectionSyncOut`).
#[derive(Clone, Debug, Default, Deserialize)]
pub struct SyncEntry {
    pub connection_id: String,
    pub provider: String,
    pub ok: bool,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub accounts: Vec<SyncAccount>,
    #[serde(default)]
    pub issues: Vec<SyncIssue>,
    #[serde(default)]
    pub errors: Vec<String>,
}

/// The line a finished sync leaves (the web's `SyncResult` for every connection).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SyncLine {
    /// "4 new transactions · 2 connections synced".
    pub summary: String,
    /// " · SimpleFIN did not sync: …", one per failed connection (shown in the negative colour).
    pub failed: Vec<String>,
    /// " · SimpleFIN reported with the latest sync: Example Bank needs a new login": what the
    /// providers said, where the web links to Settings → Connections (not in the beta, L29).
    pub reported: Option<String>,
}

impl SyncLine {
    /// The whole line, as a screen reader hears it.
    pub fn text(&self) -> String {
        let mut s = self.summary.clone();
        for f in &self.failed {
            s.push_str(f);
        }
        if let Some(r) = &self.reported {
            s.push_str(r);
        }
        s
    }
}

fn plural(n: i64, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// What a sync of every connection brought.
pub fn sync_line(entries: &[SyncEntry]) -> SyncLine {
    let synced: Vec<&SyncEntry> = entries.iter().filter(|e| e.ok).collect();
    let failed: Vec<&SyncEntry> = entries.iter().filter(|e| !e.ok).collect();
    let imported: i64 = synced
        .iter()
        .flat_map(|e| &e.accounts)
        .map(|a| a.imported)
        .sum();
    let new_rows = if imported > 0 {
        plural(imported, "new transaction", "new transactions")
    } else {
        "No new transactions".into()
    };
    let connections = if failed.is_empty() {
        format!(
            "{} synced",
            plural(synced.len() as i64, "connection", "connections")
        )
    } else {
        format!("{} of {} connections synced", synced.len(), entries.len())
    };
    let mut providers: Vec<String> = Vec::new();
    let mut said: Vec<String> = Vec::new();
    for e in synced
        .iter()
        .filter(|e| !e.issues.is_empty() || !e.errors.is_empty())
    {
        let name = provider_name(&e.provider);
        if !providers.contains(&name) {
            providers.push(name);
        }
        for m in e
            .issues
            .iter()
            .map(|i| i.msg.trim().to_string())
            .chain(e.errors.iter().map(|x| x.trim().to_string()))
        {
            if !m.is_empty() && !said.contains(&m) {
                said.push(m);
            }
        }
    }
    SyncLine {
        summary: format!("{new_rows} · {connections}"),
        failed: failed
            .iter()
            .map(|e| {
                format!(
                    " · {} did not sync: {}",
                    provider_name(&e.provider),
                    e.error.as_deref().unwrap_or("the sync failed")
                )
            })
            .collect(),
        reported: (!providers.is_empty()).then(|| {
            let mut s = format!(
                " · {} reported with the latest sync",
                providers.join(" and ")
            );
            if !said.is_empty() {
                s.push_str(": ");
                s.push_str(&said.join("; "));
            }
            s
        }),
    }
}

// ---- live balances --------------------------------------------------------------------------------

/// How long a changed row glows (DESIGN.md §4).
pub const GLOW: Duration = crate::live::glow::GLOW;
/// A notice older than this no longer belongs to an update.
const NOTICE_MAX_AGE: Duration = Duration::from_secs(5);

/// A row's shown values before a live change: only the ones that changed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Previous {
    pub name: Option<String>,
    pub balance: Option<String>,
}

impl Previous {
    pub fn between(old: &AccountRow, new: &AccountRow) -> Option<Self> {
        let p = Previous {
            name: (old.name != new.name).then(|| old.name.clone()),
            balance: (old.balance_display() != new.balance_display())
                .then(|| old.balance_display().unwrap_or_else(|| "—".into())),
        };
        let other = old.type_label() != new.type_label()
            || old.badges() != new.badges()
            || old.path != new.path;
        (p != Previous::default() || other).then_some(p)
    }

    /// For screen readers: "was $10.00".
    pub fn spoken(&self) -> String {
        let mut parts = Vec::new();
        if let Some(b) = &self.balance {
            parts.push(format!("was {}", b.replacen('-', "minus ", 1)));
        }
        if let Some(n) = &self.name {
            parts.push(format!("was {n}"));
        }
        parts.join(", ")
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RowGlow {
    pub started: Instant,
    pub previous: Previous,
    pub by_agent: bool,
}

#[derive(Clone, Debug)]
struct Notice {
    at: Instant,
    accounts: Vec<String>,
    by_agent: bool,
    bulk: bool,
}

/// The page's glows: rows whose shown values a live answer changed, and new rows.
#[derive(Default)]
pub struct Glows {
    rows: HashMap<String, RowGlow>,
    notices: Vec<Notice>,
}

impl Glows {
    /// A `changed` notice arrived (before the update it causes). It names transactions and
    /// other entities; an account it names glows even when nothing it shows changed, and a
    /// notice from a claimed agent request gives the agent's name to the rows its update
    /// changes (a balance moves because a transaction did).
    pub fn notice(&mut self, c: &Changed, now: Instant) {
        // A notice no update followed (the write did not touch this read) is let go.
        self.notices
            .retain(|n| now.saturating_duration_since(n.at) <= NOTICE_MAX_AGE);
        self.notices.push(Notice {
            at: now,
            accounts: c
                .entities
                .iter()
                .filter(|e| e.kind == "account")
                .map(|e| e.id.clone())
                .collect(),
            by_agent: c.by_agent(),
            bulk: c.bulk,
        });
    }

    /// An answer replaced the rows: glow what changed and what the pending notices name.
    /// Returns the ids that now glow (none after a bulk notice, which refreshes quietly).
    pub fn update(&mut self, old: &[AccountRow], new: &[AccountRow], now: Instant) -> Vec<String> {
        let notices: Vec<Notice> = std::mem::take(&mut self.notices)
            .into_iter()
            .filter(|n| now.duration_since(n.at) <= NOTICE_MAX_AGE)
            .collect();
        if notices.iter().any(|n| n.bulk) {
            return Vec::new();
        }
        let by_agent = notices.iter().any(|n| n.by_agent);
        let named: HashSet<&str> = notices
            .iter()
            .flat_map(|n| n.accounts.iter().map(String::as_str))
            .collect();
        let before: HashMap<&str, &AccountRow> = old.iter().map(|r| (r.id.as_str(), r)).collect();
        let mut lit = Vec::new();
        for r in new {
            let previous = match before.get(r.id.as_str()) {
                None => Some(Previous::default()),
                Some(o) => Previous::between(o, r),
            };
            let previous = match previous {
                Some(p) => p,
                None if named.contains(r.id.as_str()) => Previous::default(),
                None => continue,
            };
            self.rows.insert(
                r.id.clone(),
                RowGlow {
                    started: now,
                    previous,
                    by_agent,
                },
            );
            lit.push(r.id.clone());
        }
        lit
    }

    /// The row's glow and its strength, 1.0 at the start fading to 0.0 at the end of [`GLOW`].
    pub fn get(&self, id: &str, now: Instant) -> Option<(&RowGlow, f32)> {
        let g = self.rows.get(id)?;
        let age = now.saturating_duration_since(g.started);
        (age < GLOW).then(|| (g, 1.0 - age.as_secs_f32() / GLOW.as_secs_f32()))
    }

    /// Drop finished glows; true while any is still showing.
    pub fn prune(&mut self, now: Instant) -> bool {
        self.rows
            .retain(|_, g| now.saturating_duration_since(g.started) < GLOW);
        !self.rows.is_empty()
    }

    pub fn clear(&mut self) {
        self.rows.clear();
        self.notices.clear();
    }
}
