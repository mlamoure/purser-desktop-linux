//! Everything the account page says outside the rows, in the web's words: the header's facts
//! line (`AccountHeader.tsx`), the balance summary band and its cards (`BalanceSummary.tsx`),
//! the views' notes and empty lines, the saved messages, and a row's history
//! (`transactionHistory.ts`).

use super::views::{Filters, Shown, View};
use super::wire::{AccountDetail, BankSnapshot, Figures, History, HistoryActor, HistoryChange};
use crate::bills::dates::format_date;
use crate::bills::rows::sign;

fn money(v: &str, currency: &str) -> String {
    crate::kit::values::money(Some(v), currency)
}

/// "$1,234.00" with a "+" on a positive amount when `always` (an offsetting difference).
fn money_signed(v: &str, currency: &str, always: bool) -> String {
    let shown = money(v, currency);
    if always && sign(v) > 0 {
        format!("+{shown}")
    } else {
        shown
    }
}

fn transactions(n: i64) -> String {
    format!("{n} transaction{}", if n == 1 { "" } else { "s" })
}

/// The account's type in words: the header's type icon names it on hover, on keyboard focus
/// and to a screen reader (purser#1489): "Checking account", "Credit card", "House".
pub fn type_name(a: &AccountDetail) -> String {
    if a.account_type == "property" {
        return crate::accounts::asset_kind_words(a.asset.as_ref().and_then(|k| k.kind.as_deref()))
            .to_string();
    }
    let label = crate::accounts::type_words(&a.account_type);
    if ["checking", "savings", "cash", "brokerage"].contains(&a.account_type.as_str()) {
        format!("{label} account")
    } else {
        label
    }
}

/// An investment account's kind in words (the web's `INVESTMENT_KIND_LABELS`, decision 336).
pub const INVESTMENT_KINDS: &[(&str, &str)] = &[
    ("brokerage", "Brokerage"),
    ("stock_plan", "Stock plan"),
    ("traditional_ira", "Traditional IRA"),
    ("roth_ira", "Roth IRA"),
    ("401k", "401(k) or 403(b)"),
    ("roth_401k", "Roth 401(k)"),
    ("hsa", "HSA"),
    ("529", "529 plan"),
    ("other", "Other"),
];

/// A brokerage account's two pills under its name, as the web's header: its kind and its tax
/// type ("Brokerage", "Taxable"). Other accounts have none.
pub fn pills(a: &AccountDetail) -> Vec<String> {
    if a.account_type != "brokerage" {
        return Vec::new();
    }
    [
        (INVESTMENT_KINDS, a.investment_kind.as_deref()),
        (
            crate::kit::values::TAX_TREATMENTS,
            a.tax_treatment.as_deref(),
        ),
    ]
    .into_iter()
    .filter(|(_, code)| code.is_some_and(|c| !c.is_empty()))
    .map(|(map, code)| crate::kit::values::choice(map, code))
    .collect()
}

/// The line under a brokerage account's balance when it is the cash plus the holdings: "cash
/// $0.00 + holdings as of Dec 24, 2026" (the web's header).
pub fn balance_method_line(a: &AccountDetail) -> Option<String> {
    if a.balance_method.as_deref() != Some("postings+holdings") {
        return None;
    }
    let cash = crate::kit::values::money(a.postings_balance.as_deref(), a.currency());
    let as_of = a
        .balance_as_of
        .as_deref()
        .map(|d| format!(" as of {}", crate::kit::values::date(d)))
        .unwrap_or_default();
    Some(format!("cash {cash} + holdings{as_of}"))
}

/// Account types with a minimum balance (the web's `FLOOR_TYPES`).
const FLOOR_TYPES: [&str; 4] = ["checking", "savings", "cash", "credit_card"];

/// When the account's connection last synced, as the header's Last synced field says it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LastSync<'a> {
    /// No connection read yet (or none fills the account): no field.
    Unknown,
    /// The connection has not fetched yet.
    Never,
    /// Its last fetch's timestamp.
    At(&'a str),
}

/// The header's labelled fields (purser#1489, decision 415): only what is set. Where the
/// transactions come from: Synced through (the provider) and Last synced ("Dec 18, 2026,
/// 6:02 AM · 5 minutes ago", in the desktop's time zone as L30), or Transactions: Entered by
/// hand; a brokerage account's Holdings from; Minimum balance when set; a card's Statement
/// closes. `now` is the Unix time the relative words count from.
pub fn fields(a: &AccountDetail, last: LastSync<'_>, now: i64) -> Vec<(String, String)> {
    let mut f: Vec<(String, String)> = Vec::new();
    let provider = a
        .feed_provider
        .as_deref()
        .map(crate::accounts::provider_name);
    match &provider {
        Some(p) => {
            f.push(("Synced through".into(), p.clone()));
            match last {
                LastSync::Unknown => {}
                LastSync::Never => f.push(("Last synced".into(), "Not synced yet".into())),
                LastSync::At(ts) => {
                    let clock =
                        crate::agent::time::parse(ts).and_then(crate::accounts::local_clock_words);
                    let ago = crate::agent::time::relative(ts, now);
                    let value = match (clock, ago) {
                        (Some(c), Some(r)) => format!("{c} · {r}"),
                        (Some(c), None) => c,
                        (None, Some(r)) => r,
                        (None, None) => ts.to_string(),
                    };
                    f.push(("Last synced".into(), value));
                }
            }
        }
        None => f.push(("Transactions".into(), "Entered by hand".into())),
    }
    if a.account_type == "brokerage" {
        let from = if a.holdings_source.as_deref() == Some("manual") {
            Some("entered in Purser".to_string())
        } else {
            provider.clone()
        };
        if let Some(from) = from {
            f.push(("Holdings from".into(), from));
        }
    }
    if FLOOR_TYPES.contains(&a.account_type.as_str())
        && let Some(m) = &a.min_balance
    {
        f.push(("Minimum balance".into(), money(m, a.currency())));
    }
    if a.account_type == "credit_card"
        && let Some(day) = a.statement_close_day
    {
        f.push(("Statement closes".into(), format!("Day {day}")));
    }
    f
}

/// The pill between the two balances.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Pill {
    /// "N not cleared · $X": a button that opens Not cleared.
    NotCleared(String),
    Same,
    NotCompared,
    Difference(String),
}

impl Pill {
    pub fn words(&self) -> String {
        match self {
            Pill::NotCleared(s) | Pill::Difference(s) => s.clone(),
            Pill::Same => "Same".into(),
            Pill::NotCompared => "not compared".into(),
        }
    }
}

/// The balance summary band, in words.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Summary {
    /// "Purser balance" figure.
    pub purser: String,
    pub balance_label: &'static str,
    pub holdings_detail: Option<String>,
    /// "Credit remaining $X of $Y", or "$X over your limit" (`over` true).
    pub credit: Option<(String, bool)>,
    /// The Purser balance's card lines (label, value).
    pub purser_card: Vec<(String, String)>,
    /// What a screen reader hears after the figure.
    pub purser_spoken: String,
    pub pill: Option<Pill>,
    /// "Difference $X" beside a not-cleared pill.
    pub difference: Option<String>,
    /// The online balance figure; None says "The bank sent no balance to compare".
    pub online: Option<String>,
    /// "as of Dec 12, 2 days ago" and whether it is stale.
    pub as_of: Option<(String, bool)>,
    pub online_card: Vec<(String, String)>,
    /// No online balance and no available credit, but figures: the line on the right.
    pub unavailable: Option<&'static str>,
}

/// Loans and investments without a comparison may have no register figures at all.
/// Keep their ordinary header balance separate from the bank-valued comparison.
pub fn comparison_note(a: &AccountDetail) -> Option<&'static str> {
    let snapshot = a.bank_snapshot.as_ref()?;
    if snapshot.comparison.is_some() || !matches!(a.account_type.as_str(), "brokerage" | "loan") {
        return None;
    }
    match snapshot.comparison_unavailable.as_deref()? {
        "not_connected" | "account_closed" | "connection_disabled" => None,
        "no_bank_balance" => Some("The bank sent no balance to compare"),
        _ => Some("No comparison available"),
    }
}

/// The band, when the account has a balance to show (the web's `BalanceSummary`).
pub fn summary(a: &AccountDetail) -> Option<Summary> {
    let currency = a.currency();
    let card = a.account_type == "credit_card";
    let snapshot = a.bank_snapshot.clone().unwrap_or_default();
    // Without a bank feed the figures are the Not cleared tab's: there is no online balance to
    // set beside them.
    let figures = snapshot
        .figures()
        .filter(|_| snapshot.status != "not_connected")
        .cloned();
    let signed = figures
        .as_ref()
        .map(|f| f.purser_balance.clone())
        .or_else(|| a.today_balance.clone())?;
    a.bank_snapshot.as_ref()?;
    let purser = money(&signed, currency);
    let mut s = Summary {
        purser: purser.clone(),
        balance_label: "Purser balance",
        ..Summary::default()
    };
    if card && let Some(limit) = &a.credit_limit {
        let remaining =
            crate::model::sum_decimal([limit.as_str(), signed.as_str()]).unwrap_or_default();
        if sign(&remaining) < 0 {
            let abs = remaining.trim_start_matches('-');
            s.credit = Some((format!("{} over your limit", money(abs, currency)), true));
        } else {
            s.credit = Some((
                format!(
                    "Credit remaining {} of {}",
                    money(&remaining, currency),
                    money(limit, currency)
                ),
                false,
            ));
        }
    }
    if let Some(f) = &figures {
        let cleared = money(&f.cleared_balance, currency);
        let pending = money(&f.pending_at_bank_total, currency);
        let uncleared = money(&f.uncleared_total, currency);
        s.purser_card.push(("Cleared".into(), cleared.clone()));
        if f.pending_at_bank_count > 0 {
            s.purser_card
                .push(("Pending at the bank".into(), pending.clone()));
        }
        s.purser_card.push((
            format!("Not cleared · {}", f.uncleared_count),
            uncleared.clone(),
        ));
        s.purser_card
            .push(("Purser balance".into(), purser.clone()));
        let mut spoken = format!("Cleared {cleared}.");
        if f.pending_at_bank_count > 0 {
            spoken.push_str(&format!(" Pending at the bank {pending}."));
        }
        spoken.push_str(&format!(
            " Not cleared, {}, {uncleared}. Transactions dated after today are not counted.",
            transactions(f.uncleared_count)
        ));
        s.purser_spoken = spoken;
    }
    let stale = snapshot.freshness == "stale";
    let comparison = snapshot.comparison.as_ref();
    if let Some(c) = comparison
        && let (Some(cash), Some(value)) = (&c.cash_balance, &c.holdings_value)
    {
        let cash = money(cash, currency);
        let value = money(value, currency);
        s.balance_label = "Purser balance at the bank's values";
        s.holdings_detail = Some(format!("cash {cash} + holdings {value}"));
        s.purser_spoken.push_str(&format!(
            " Cash {cash}. Holdings at the bank's values {value}."
        ));
        s.purser_card.push(("Cash".into(), cash));
        s.purser_card
            .push(("Holdings at the bank's values".into(), value));
    }
    let report = comparison
        .and(snapshot.balance.as_deref())
        .map(|b| money(b, currency));
    if let (Some(_), Some(c)) = (&report, comparison) {
        s.pill = pill(c, stale, currency, &mut s.difference);
    }
    let day = snapshot
        .balance_at
        .as_deref()
        .map(|t| t.get(..10).unwrap_or(t).to_string())
        .or_else(|| snapshot.balance_date.clone())
        .map(|d| format_date(Some(&d)));
    let available = snapshot.available_balance.as_deref().map(|v| {
        if card {
            match &snapshot.currency {
                Some(c) => money(v, c),
                None => v.to_string(),
            }
        } else {
            money(v, currency)
        }
    });
    let available_label = if card {
        "Available credit (from the bank)"
    } else {
        "Available balance"
    };
    if report.is_none() && !(card && available.is_some()) {
        s.unavailable = match snapshot.comparison_unavailable.as_deref() {
            Some("no_bank_balance") => Some("The bank sent no balance to compare"),
            Some(_) => Some("No comparison available"),
            None if figures.is_some() => Some("The bank sent no balance to compare"),
            None => None,
        };
    } else {
        s.online = report.clone();
        if let Some(r) = &report {
            s.online_card.push(("The bank reported".into(), r.clone()));
        }
        if let Some(d) = &day {
            s.online_card.push(("As of".into(), d.clone()));
            let short = d.split(',').next().unwrap_or(d).to_string();
            let age = snapshot
                .age_days
                .filter(|_| stale)
                .map(|n| format!(", {n} day{} ago", if n == 1 { "" } else { "s" }))
                .unwrap_or_default();
            s.as_of = Some((format!("as of {short}{age}"), stale));
        }
        if let Some(av) = &available {
            s.online_card.push((available_label.into(), av.clone()));
        }
    }
    Some(s)
}

fn pill(c: &Figures, stale: bool, currency: &str, difference: &mut Option<String>) -> Option<Pill> {
    if stale {
        return Some(Pill::NotCompared);
    }
    let diff = c.difference.as_deref().unwrap_or("0");
    let direction = sign(diff);
    let not_cleared = sign(&c.not_cleared_total);
    let remainder = sign(c.unexplained_difference.as_deref().unwrap_or("0"));
    if direction == 0 {
        return (c.not_cleared_count == 0).then_some(Pill::Same);
    }
    let mut out = None;
    if not_cleared != 0 {
        out = Some(Pill::NotCleared(format!(
            "{} not cleared · {}",
            c.not_cleared_count,
            money(&c.not_cleared_total, currency)
        )));
    }
    if remainder != 0 {
        let offsetting = not_cleared == -direction || remainder == -direction;
        let label = format!("Difference {}", money_signed(diff, currency, offsetting));
        if out.is_some() {
            *difference = Some(label);
        } else {
            out = Some(Pill::Difference(label));
        }
    }
    out
}

/// Not cleared's note under the filters, by whether the account has a bank feed.
pub fn not_cleared_note(f: &Figures, has_feed: bool) -> &'static str {
    if !has_feed {
        "In Purser and not marked cleared yet."
    } else if f.not_cleared_count > f.uncleared_count {
        "In Purser today, still to clear. The online balance leaves out transactions pending at the bank."
    } else {
        "In Purser today, not yet seen by the online sync. Each one clears by itself when the bank's transaction arrives."
    }
}

/// Not cleared's total under the list: ("N transactions[ on this account]", "$X").
pub fn not_cleared_total(
    s: &BankSnapshot,
    currency: &str,
    filtered: bool,
) -> Option<(String, String)> {
    let f = s.figures()?;
    if f.not_cleared_count == 0 {
        return None;
    }
    let mut label = transactions(f.not_cleared_count);
    if filtered {
        label.push_str(" on this account");
    }
    Some((label, money(&f.not_cleared_total, currency)))
}

/// After a row is marked a securities trade and a rule for rows like it was proposed.
pub const TRADE_RULE: &str =
    "Marked as a securities trade. A rule for rows like this one is waiting in Needs attention.";

/// The empty list's words, by whether the account has a bank feed.
pub fn empty(filters: &Filters, has_feed: bool) -> &'static str {
    match filters.view {
        View::NotCleared if !filters.filtered() && !has_feed => {
            "Everything on this account is cleared."
        }
        View::NotCleared if !filters.filtered() => {
            "Nothing is waiting for the bank on this account."
        }
        View::Upcoming if !filters.filtered() => "Nothing is planned on this account.",
        // No filter and nothing in the account: say so (A15), in the web's words for a ledger
        // with no transactions (Overview's Recent transactions); "match" is for a filter.
        View::All if !filters.filtered() && filters.shown == Shown::All => {
            "No transactions yet. Connect a bank feed or import a file to see them here."
        }
        _ => "No transactions match.",
    }
}

/// What a saved manual transaction says (the web's `onDone`).
pub fn saved(waiting: bool, ahead: bool, transfer: bool, view: View) -> String {
    if !waiting {
        return "Saved.".into();
    }
    let mut s = if transfer {
        "Saved. It stays out of the balance until it matches the bank's transaction.".to_string()
    } else {
        "Saved. It counts from its date and remains not cleared until it matches.".to_string()
    };
    if ahead && view != View::Upcoming {
        s.push_str(" Dated ahead, it is listed under Upcoming until its date.");
    }
    s
}

// ---- a row's history -------------------------------------------------------------------------

/// Who an actor is: "You", a person's name, a token's name ("my-agent (Alex's)").
pub fn actor_name(a: &HistoryActor) -> String {
    match a.kind.as_str() {
        "purser" => "Purser".into(),
        "person" => {
            if a.is_you {
                "You".into()
            } else {
                a.user
                    .as_ref()
                    .map(|u| u.name.clone())
                    .unwrap_or_else(|| "Another person".into())
            }
        }
        _ => match (&a.token, &a.user) {
            (Some(t), Some(u)) if !u.is_you => format!("{} ({}'s)", t.name, u.name),
            (Some(t), _) => t.name.clone(),
            (None, Some(u)) => format!("An API token of {}'s", u.name),
            (None, None) => "Another person's API token".into(),
        },
    }
}

fn channel_words(c: Option<&str>) -> Option<&'static str> {
    match c? {
        "ui" => Some("Purser UI"),
        "mcp" => Some("via MCP"),
        "rest" => Some("via the REST API"),
        _ => None,
    }
}

fn instant(ts: &str) -> String {
    let day = ts.get(..10).unwrap_or(ts);
    let time = ts.get(11..16).map(|t| format!(" {t}")).unwrap_or_default();
    format!("{}{time}", format_date(Some(day)))
}

/// One line of the history panel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HistoryLine {
    pub what: String,
    pub detail: Option<String>,
    /// "You · Purser UI".
    pub by: String,
    pub when: String,
}

/// The history in lines: the Created block first, then the changes, newest last.
pub fn history_lines(h: &History) -> Vec<HistoryLine> {
    let mut out = Vec::new();
    let join = |parts: Vec<Option<String>>| {
        let kept: Vec<String> = parts.into_iter().flatten().collect();
        (!kept.is_empty()).then(|| kept.join(" · "))
    };
    match &h.created {
        None => out.push(HistoryLine {
            what: "Created".into(),
            detail: Some("Corrected more times than its history follows back".into()),
            by: "Not known".into(),
            when: String::new(),
        }),
        Some(c) => {
            let (who, how, at, prefix) = match c.source.as_str() {
                "person" => (
                    c.actor
                        .as_ref()
                        .map(actor_name)
                        .unwrap_or_else(|| "Another person".into()),
                    Some("Signed in to the Purser UI".to_string()),
                    c.at.clone(),
                    "",
                ),
                "api_token" => {
                    let token = c.actor.as_ref().and_then(|a| a.token.as_ref());
                    let kind = token.map(|t| match &t.revoked_at {
                        Some(r) => format!("API token, revoked {}", format_date(r.get(..10))),
                        None => "API token".into(),
                    });
                    (
                        c.actor
                            .as_ref()
                            .map(actor_name)
                            .unwrap_or_else(|| "Another person's API token".into()),
                        join(vec![
                            kind,
                            channel_words(c.channel.as_deref()).map(String::from),
                        ]),
                        c.at.clone(),
                        "",
                    )
                }
                "bank_feed" => (
                    "From the bank feed".into(),
                    c.feed.as_ref().and_then(|f| {
                        join(vec![
                            f.connection.clone(),
                            Some(crate::accounts::provider_name(&f.provider)),
                        ])
                    }),
                    c.feed
                        .as_ref()
                        .and_then(|f| f.synced_at.clone())
                        .unwrap_or_else(|| c.at.clone()),
                    "Synced ",
                ),
                "file_import" => (
                    "From a file import".into(),
                    join(vec![
                        c.file.as_ref().map(|f| file_format(&f.format)),
                        c.actor
                            .as_ref()
                            .map(|a| format!("imported by {}", actor_name(a))),
                    ]),
                    c.file
                        .as_ref()
                        .and_then(|f| f.imported_at.clone())
                        .unwrap_or_else(|| c.at.clone()),
                    "",
                ),
                _ => (
                    "Purser".into(),
                    join(vec![
                        c.purser.as_ref().and_then(|p| p.label.clone()),
                        c.actor
                            .as_ref()
                            .map(|a| format!("started by {}", actor_name(a))),
                    ]),
                    c.at.clone(),
                    "",
                ),
            };
            out.push(HistoryLine {
                what: "Created".into(),
                detail: how,
                by: who,
                when: format!("{prefix}{}", instant(&at)),
            });
            // The row's text from where it came (purser#1487): the register shows the memo.
            if let Some((label, text)) = created_text(c) {
                out.push(HistoryLine {
                    what: label.into(),
                    detail: Some(text),
                    by: String::new(),
                    when: String::new(),
                });
            }
        }
    }
    for c in &h.changes {
        out.push(change_line(c));
    }
    out
}

/// The row's text from where it came, as the History's Created block says it (the web's
/// `createdText`): "Bank text" from the feed, "Imported text" from a file, "Text entered" for an
/// older manual transaction's description; none for rows Purser made.
pub fn created_text(c: &super::wire::HistoryCreated) -> Option<(&'static str, String)> {
    let text = c
        .bank_text
        .as_deref()
        .map(str::trim)
        .filter(|t| !t.is_empty())?;
    let label = match c.source.as_str() {
        "bank_feed" => "Bank text",
        "file_import" => "Imported text",
        "person" | "api_token" => "Text entered",
        _ => return None,
    };
    Some((label, text.to_string()))
}

fn file_format(f: &str) -> String {
    match f {
        "qif" => "QIF".into(),
        "quicken" => "Quicken".into(),
        "csv" => "CSV".into(),
        "ofx" => "OFX".into(),
        "qfx" => "QFX".into(),
        other => other.to_uppercase(),
    }
}

pub(crate) fn change_line(c: &HistoryChange) -> HistoryLine {
    let mut how = Vec::new();
    if c.actor.kind == "api_token" && c.actor.token.is_some() {
        how.push("API token".to_string());
    }
    if let Some(ch) = channel_words(c.channel.as_deref()) {
        how.push(ch.to_string());
    }
    let who = actor_name(&c.actor);
    HistoryLine {
        what: c.label.clone(),
        detail: c.detail.clone(),
        by: if how.is_empty() {
            who
        } else {
            format!("{who} · {}", how.join(" · "))
        },
        when: instant(&c.at),
    }
}

/// The note under a history whose start may be missing.
pub fn history_incomplete(h: &History) -> Option<String> {
    h.may_be_incomplete.then(|| {
        format!(
            "Changes older than {} days, or past what one history reads, may be missing.",
            h.retention_days
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::register::wire::{HistoryCreated, HistoryUser};

    fn account(t: &str) -> AccountDetail {
        AccountDetail {
            id: "a1".into(),
            name: "Everyday Checking".into(),
            path: "assets.checking".into(),
            account_type: t.into(),
            currency: Some("USD".into()),
            ..AccountDetail::default()
        }
    }

    #[test]
    fn the_header_says_only_what_is_set() {
        let mut a = account("checking");
        assert_eq!(type_name(&a), "Checking account");
        let pairs = |f: Vec<(String, String)>| -> Vec<String> {
            f.into_iter().map(|(k, v)| format!("{k}: {v}")).collect()
        };
        // A manual account: where its transactions come from, and nothing unset.
        assert_eq!(
            pairs(fields(&a, LastSync::Unknown, 0)),
            ["Transactions: Entered by hand"]
        );
        a.feed_provider = Some("simplefin".into());
        a.min_balance = Some("500.00".into());
        assert_eq!(
            pairs(fields(&a, LastSync::Never, 0)),
            [
                "Synced through: SimpleFIN",
                "Last synced: Not synced yet",
                "Minimum balance: $500.00"
            ]
        );
        let at = crate::agent::time::parse("2026-12-18T06:02:00Z").unwrap();
        let f = fields(&a, LastSync::At("2026-12-18T06:02:00Z"), at + 300);
        // The clock time in the desktop's zone, then how long ago; where no zone can be read
        // (a bare container), the relative words alone (L30).
        let expected = match crate::accounts::local_clock_words(at) {
            Some(c) => format!("{c} · 5 minutes ago"),
            None => "5 minutes ago".into(),
        };
        assert_eq!(f[1].1, expected);
        let mut c = account("credit_card");
        assert_eq!(type_name(&c), "Credit card");
        c.statement_close_day = Some(21);
        assert_eq!(
            pairs(fields(&c, LastSync::Unknown, 0)),
            ["Transactions: Entered by hand", "Statement closes: Day 21"]
        );
        let mut b = account("brokerage");
        b.holdings_source = Some("manual".into());
        assert_eq!(type_name(&b), "Brokerage account");
        assert_eq!(
            pairs(fields(&b, LastSync::Unknown, 0)),
            [
                "Transactions: Entered by hand",
                "Holdings from: entered in Purser"
            ]
        );
        let mut h = account("property");
        h.asset = Some(crate::register::wire::AssetKind {
            kind: Some("house".into()),
        });
        assert_eq!(type_name(&h), "House");
    }

    fn snapshot(comparison: Figures) -> BankSnapshot {
        BankSnapshot {
            balance: Some("1000.00".into()),
            balance_date: Some("2026-12-12".into()),
            freshness: "fresh".into(),
            comparison: Some(comparison),
            ..BankSnapshot::default()
        }
    }

    fn figures(diff: &str, nc_count: i64, nc_total: &str, unexplained: &str) -> Figures {
        Figures {
            purser_balance: "950.00".into(),
            cleared_balance: "1000.00".into(),
            uncleared_count: nc_count,
            uncleared_total: nc_total.into(),
            not_cleared_count: nc_count,
            not_cleared_total: nc_total.into(),
            difference: Some(diff.into()),
            unexplained_difference: Some(unexplained.into()),
            pending_at_bank_total: "0".into(),
            ..Figures::default()
        }
    }

    #[test]
    fn the_band_compares_the_balances() {
        let mut a = account("checking");
        a.bank_snapshot = Some(snapshot(figures("-50.00", 2, "-50.00", "0")));
        let s = summary(&a).unwrap();
        assert_eq!(s.purser, "$950.00");
        assert_eq!(s.online.as_deref(), Some("$1,000.00"));
        assert_eq!(
            s.pill,
            Some(Pill::NotCleared("2 not cleared · -$50.00".into()))
        );
        assert_eq!(s.as_of, Some(("as of Dec 12".into(), false)));
        assert!(
            s.purser_spoken
                .contains("Not cleared, 2 transactions, -$50.00")
        );
        // The same balances with nothing waiting.
        a.bank_snapshot = Some(snapshot(figures("0", 0, "0", "0")));
        assert_eq!(summary(&a).unwrap().pill, Some(Pill::Same));
        // A difference nothing explains.
        a.bank_snapshot = Some(snapshot(figures("12.00", 0, "0", "12.00")));
        assert_eq!(
            summary(&a).unwrap().pill,
            Some(Pill::Difference("Difference $12.00".into()))
        );
        // A stale online balance is not compared.
        let mut stale = snapshot(figures("12.00", 0, "0", "12.00"));
        stale.freshness = "stale".into();
        stale.age_days = Some(3);
        a.bank_snapshot = Some(stale);
        let s = summary(&a).unwrap();
        assert_eq!(s.pill, Some(Pill::NotCompared));
        assert_eq!(s.as_of, Some(("as of Dec 12, 3 days ago".into(), true)));
    }

    #[test]
    fn brokerage_uses_the_comparison_instead_of_the_current_portfolio_value() {
        let mut a = account("brokerage");
        a.today_balance = Some("1100.00".into());
        let mut comparison = figures("-50.00", 0, "0", "-50.00");
        comparison.cash_balance = Some("150.00".into());
        comparison.holdings_value = Some("800.00".into());
        a.bank_snapshot = Some(snapshot(comparison));
        let s = summary(&a).unwrap();
        assert_eq!(s.balance_label, "Purser balance at the bank's values");
        assert_eq!(s.purser, "$950.00");
        assert_eq!(
            s.holdings_detail.as_deref(),
            Some("cash $150.00 + holdings $800.00")
        );
        assert!(
            s.purser_spoken
                .contains("Cash $150.00. Holdings at the bank's values $800.00.")
        );
        assert!(s.purser_card.ends_with(&[
            ("Cash".into(), "$150.00".into()),
            ("Holdings at the bank's values".into(), "$800.00".into())
        ]));
    }

    #[test]
    fn loans_show_the_lenders_comparison_and_waiting_split_count() {
        let mut a = account("loan");
        a.bank_snapshot = Some(snapshot(figures("-50.00", 1, "-50.00", "0")));
        let s = summary(&a).unwrap();
        assert_eq!(s.balance_label, "Purser balance");
        assert_eq!(s.online.as_deref(), Some("$1,000.00"));
        assert_eq!(
            s.pill,
            Some(Pill::NotCleared("1 not cleared · -$50.00".into()))
        );
        assert!(s.holdings_detail.is_none());
    }

    #[test]
    fn missing_holdings_and_future_reasons_keep_the_account_readable() {
        for reason in ["no_holdings", "unpriced_holdings", "future_reason"] {
            let a: AccountDetail = serde_json::from_value(serde_json::json!({
                "type": "brokerage", "balance": "220.00",
                "bank_snapshot": {"balance": "250.00", "comparison_unavailable": reason}
            }))
            .unwrap();
            assert!(summary(&a).is_none());
            assert_eq!(comparison_note(&a), Some("No comparison available"));
        }
    }

    /// #1665: figures without a bank feed are the Not cleared tab's; there is no band.
    #[test]
    fn an_account_without_a_feed_has_figures_and_no_band() {
        let mut a = account("cash");
        let mut own = figures("0", 1, "-5.00", "0");
        own.difference = None;
        a.bank_snapshot = Some(BankSnapshot {
            status: "not_connected".into(),
            comparison_unavailable: Some("not_connected".into()),
            register_balance: Some(own),
            ..BankSnapshot::default()
        });
        assert!(summary(&a).is_none());
        let s = a.bank_snapshot.as_ref().unwrap();
        assert_eq!(
            not_cleared_total(s, "USD", false),
            Some(("1 transaction".into(), "-$5.00".into()))
        );
        let f = s.figures().unwrap();
        assert!(!a.has_feed());
        assert_eq!(
            not_cleared_note(f, false),
            "In Purser and not marked cleared yet."
        );
        assert!(not_cleared_note(f, true).contains("the online sync"));
        let tab = Filters {
            view: View::NotCleared,
            ..Filters::default()
        };
        assert_eq!(empty(&tab, false), "Everything on this account is cleared.");
        for v in View::ALL {
            assert!(!v.hint(false).contains("bank"));
        }
        // A card with a limit still says its credit, and nothing of a comparison with a bank.
        a.account_type = "credit_card".into();
        a.credit_limit = Some("1000.00".into());
        a.today_balance = Some("-200.00".into());
        let s = summary(&a).unwrap();
        assert_eq!(s.purser, "-$200.00");
        assert_eq!(
            s.credit,
            Some(("Credit remaining $800.00 of $1,000.00".into(), false))
        );
        assert_eq!((s.pill, s.online), (None, None));
    }

    #[test]
    fn a_card_says_its_credit() {
        let mut a = account("credit_card");
        a.credit_limit = Some("1000.00".into());
        a.today_balance = Some("-1200.00".into());
        a.bank_snapshot = Some(BankSnapshot::default());
        let s = summary(&a).unwrap();
        assert_eq!(s.credit, Some(("$200.00 over your limit".into(), true)));
        assert!(
            summary(&account("checking")).is_none(),
            "no snapshot, no band"
        );
    }

    #[test]
    fn history_in_words() {
        let h = History {
            created: Some(HistoryCreated {
                at: "2026-12-01T10:00:00Z".into(),
                source: "api_token".into(),
                actor: Some(HistoryActor {
                    kind: "api_token".into(),
                    token: Some(crate::register::wire::HistoryToken {
                        name: "my-agent".into(),
                        revoked_at: None,
                    }),
                    user: Some(HistoryUser {
                        name: "Alex".into(),
                        is_you: false,
                    }),
                    is_you: false,
                }),
                channel: Some("mcp".into()),
                ..HistoryCreated::default()
            }),
            changes: vec![HistoryChange {
                at: "2026-12-02T09:30:00Z".into(),
                label: "Category changed".into(),
                detail: Some("Dining → Groceries".into()),
                actor: HistoryActor {
                    kind: "person".into(),
                    is_you: true,
                    ..HistoryActor::default()
                },
                channel: Some("ui".into()),
                ..HistoryChange::default()
            }],
            ..History::default()
        };
        let lines = history_lines(&h);
        assert_eq!(lines[0].by, "my-agent (Alex's)");
        assert_eq!(lines[0].detail.as_deref(), Some("API token · via MCP"));
        assert_eq!(lines[0].when, "Dec 1, 2026 10:00");
        assert_eq!(lines[1].by, "You · Purser UI");
        assert_eq!(lines[1].what, "Category changed");
    }

    #[test]
    fn empty_and_saved_words() {
        let f = Filters {
            view: View::NotCleared,
            ..Filters::default()
        };
        assert_eq!(
            empty(&f, true),
            "Nothing is waiting for the bank on this account."
        );
        // A15: an empty account says it has no transactions yet; a filter says nothing matches.
        assert_eq!(
            empty(&Filters::default(), true),
            "No transactions yet. Connect a bank feed or import a file to see them here."
        );
        let searched = Filters {
            q: "coffee".into(),
            ..Filters::default()
        };
        assert_eq!(empty(&searched, true), "No transactions match.");
        let posted = Filters {
            shown: Shown::Posted,
            ..Filters::default()
        };
        assert_eq!(empty(&posted, true), "No transactions match.");
        assert_eq!(
            saved(true, true, false, View::All),
            "Saved. It counts from its date and remains not cleared until it matches. Dated ahead, it is listed under Upcoming until its date."
        );
        assert_eq!(saved(false, false, false, View::All), "Saved.");
    }
}
