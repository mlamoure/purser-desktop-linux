//! A split row named by what it is, and the split card its hover and keyboard focus show (the
//! web's `lib/splits.ts` and `components/SplitCard.tsx`; server #1080, #1114, decision 210).
//! UI-free: the register (`register::rows`) and the Overview (`overview::words`) take the cell's
//! words and the card's content from here, and `pages::split_card` draws the card.
//!
//! A list read carries a split's lines (`split_brief`: each line's target, its amount in the
//! row's own sign, and whether an account line still waits for its bank row). The cell reads
//! "Main line +n"; the card groups the lines Income / Expenses / Transfers (and Other) with
//! each group's subtotal, largest first, or, when every line is of one kind and runs the
//! total's way, each line's share; then the total, which is the bank amount on the split's own
//! account. Every sum is exact decimal arithmetic on the server's strings, never a float.

use crate::money::Amount;
use rust_decimal::{Decimal, RoundingStrategy};
use std::str::FromStr;

/// One split line as a list row carries it (`SplitBriefLine`).
#[derive(Clone, Copy, Debug)]
pub struct Line<'a> {
    /// A category path, or `[account path]` for an account line.
    pub target: &'a str,
    /// The line's amount in the row's own sign (money in is positive).
    pub amount: &'a str,
    /// An account line no bank row matches yet.
    pub unbacked: bool,
    /// The line takes a recommended match's difference (purser#1573).
    pub change: Option<Change<'a>>,
}

/// What a recommended match changes on a line: the difference it takes, and its scheduled
/// amount (`None` when the line was added for the difference).
#[derive(Clone, Copy, Debug)]
pub struct Change<'a> {
    pub difference: &'a str,
    pub scheduled: Option<&'a str>,
}

/// What a screen reader hears of an account line still waiting for its bank row; the card shows
/// "Waiting for its bank row" under the line.
const WAITING: &str = "waiting for its bank transaction";

fn dec(s: &str) -> Option<Decimal> {
    Decimal::from_str(s.trim().trim_start_matches('+')).ok()
}

fn sign(s: &str) -> i8 {
    dec(s).map_or(0, |d| {
        if d.is_zero() {
            0
        } else if d.is_sign_negative() {
            -1
        } else {
            1
        }
    })
}

fn size(s: &str) -> Decimal {
    dec(s).map(|d| d.abs()).unwrap_or_default()
}

fn account_of(target: &str) -> Option<&str> {
    target.strip_prefix('[').and_then(|t| t.strip_suffix(']'))
}

/// A line's name: a category's name, or "To <account>" for an account line the money leaves
/// the row for ("From <account>" for one it comes from) (`splitLineName`).
pub fn line_name(line: &Line, name: &dyn Fn(&str) -> String) -> String {
    match account_of(line.target) {
        Some(account) => format!(
            "{} {}",
            if sign(line.amount) > 0 { "From" } else { "To" },
            name(account)
        ),
        None => name(line.target),
    }
}

/// The main line: the largest line (by size) running the row's way, or, when no line does,
/// the largest line (`mainSplitLine`). The first of equal lines wins, as on the web.
pub fn main_line<'a>(lines: &[Line<'a>], row_amount: Option<&str>) -> Option<Line<'a>> {
    let largest = |of: &mut dyn Iterator<Item = &Line<'a>>| {
        of.fold(None::<Line<'a>>, |best, l| match best {
            Some(b) if size(l.amount) <= size(b.amount) => Some(b),
            _ => Some(*l),
        })
    };
    let row = row_amount.map(sign).unwrap_or(0);
    largest(&mut lines.iter().filter(|l| row != 0 && sign(l.amount) == row))
        .or_else(|| largest(&mut lines.iter()))
}

/// The cell's words and every line for a screen reader (`splitSummary`): ("Groceries +2",
/// "Groceries -$80.00; Utilities -$40.00"). A row whose lines did not come with it reads
/// "Split (n)" and lists nothing.
pub fn summary(
    lines: &[Line],
    split_lines: u32,
    row_amount: Option<&str>,
    name: &dyn Fn(&str) -> String,
    currency: &str,
) -> (String, String) {
    let Some(main) = main_line(lines, row_amount) else {
        return (format!("Split ({split_lines})"), String::new());
    };
    let others = lines.len().saturating_sub(1);
    let label = if others > 0 {
        format!("{} +{others}", line_name(&main, name))
    } else {
        line_name(&main, name)
    };
    let all = lines
        .iter()
        .map(|l| {
            format!(
                "{} {}{}",
                line_name(l, name),
                Amount::parse(l.amount).map_or_else(|| "—".into(), |a| a.display_in(currency)),
                if l.unbacked {
                    format!(" ({WAITING})")
                } else {
                    String::new()
                }
            )
        })
        .collect::<Vec<_>>()
        .join("; ");
    (label, all)
}

/// Where a line belongs on the card.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GroupKey {
    Income,
    Expenses,
    Transfers,
    Other,
}

impl GroupKey {
    pub fn title(self) -> &'static str {
        match self {
            GroupKey::Income => "Income",
            GroupKey::Expenses => "Expenses",
            GroupKey::Transfers => "Transfers",
            GroupKey::Other => "Other",
        }
    }
}

/// An `[account]` line is a transfer; a category under `income` or `expenses` (the two category
/// roots) is income or an expense; anything else is "Other" (`splitLineGroup`).
pub fn line_group(target: &str) -> GroupKey {
    if account_of(target).is_some() {
        return GroupKey::Transfers;
    }
    match target.split('.').next().unwrap_or_default() {
        "income" => GroupKey::Income,
        "expenses" => GroupKey::Expenses,
        _ => GroupKey::Other,
    }
}

/// One line on the card.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CardLine {
    pub name: String,
    /// The line's amount in the row's own sign, as the server sent it.
    pub amount: String,
    /// Whole percent of the total, on a split of one group whose lines all run the total's way.
    pub share: Option<u32>,
    /// An account line no bank row matches yet.
    pub waiting: bool,
    /// The line takes a recommended match's difference: tinted, with this under it.
    pub changed: Option<Changed>,
    /// The line books to the account the row is seen from.
    pub this_account: bool,
}

/// A line that takes a match's difference, as the server sent its amounts ([`Change`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Changed {
    pub difference: String,
    pub scheduled: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Group {
    pub key: GroupKey,
    /// The group's lines' exact sum.
    pub subtotal: String,
    pub lines: Vec<CardLine>,
}

/// The split card's content (`splitCard`, `SplitCardBody`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Card {
    pub count: usize,
    /// Income, Expenses, Transfers, Other, the empty ones left out.
    pub groups: Vec<Group>,
    /// The lines' exact sum: the split's bank amount on its own account.
    pub total: String,
    /// "Deposited to <account>" for money in, "Paid from <account>" for money out.
    pub total_label: String,
    /// "Split into N lines", or, seen from another account, "One line of a split on <account>".
    pub title: String,
    /// Seen from another account: "<payee> · <date> · N lines".
    pub sub: Option<String>,
    /// The quiet last line saying what a click does; none where the text is not a control.
    pub hint: Option<&'static str>,
}

/// How many whole percent `part` is of `whole`, by size, rounded half up (`percentOf`).
fn percent_of(part: &str, whole: &str) -> Option<u32> {
    let (p, w) = (dec(part)?.abs(), dec(whole)?.abs());
    if w.is_zero() {
        return None;
    }
    let pct = (p * Decimal::ONE_HUNDRED / w)
        .round_dp_with_strategy(0, RoundingStrategy::MidpointAwayFromZero);
    pct.trunc().to_string().parse().ok()
}

/// The decimal string of an exact sum, to cents or finer ("-100.0000" → "-100.00") (`sumMoney`).
fn sum(of: &[&str]) -> String {
    let mut total = of
        .iter()
        .filter_map(|a| dec(a))
        .sum::<Decimal>()
        .normalize();
    if total.scale() < 2 {
        total.rescale(2);
    }
    total.to_string()
}

/// What `parts` leave of `amount`, exactly; `None` when they add up to it.
pub fn left_of<'a>(amount: &str, parts: impl Iterator<Item = &'a str>) -> Option<String> {
    let rest = dec(amount)? - parts.filter_map(dec).sum::<Decimal>();
    (!rest.is_zero()).then(|| sum(&[&rest.to_string()]))
}

/// The card for a split row; `None` when its lines did not come with it. `account` is the
/// split's own account's name (the bank amount's); `seen_from`, the path of the register the
/// row is seen in when the split belongs to another account's row (that account's lines are
/// marked "this account").
pub fn card(
    lines: &[Line],
    account: &str,
    seen_from: Option<&str>,
    name: &dyn Fn(&str) -> String,
) -> Option<Card> {
    if lines.is_empty() {
        return None;
    }
    let total = sum(&lines.iter().map(|l| l.amount).collect::<Vec<_>>());
    let total_sign = sign(&total);
    let order = [
        GroupKey::Income,
        GroupKey::Expenses,
        GroupKey::Transfers,
        GroupKey::Other,
    ];
    let present: Vec<GroupKey> = order
        .into_iter()
        .filter(|k| lines.iter().any(|l| line_group(l.target) == *k))
        .collect();
    let shares =
        present.len() == 1 && total_sign != 0 && lines.iter().all(|l| sign(l.amount) == total_sign);
    let groups = present
        .into_iter()
        .map(|key| {
            let mut of: Vec<&Line> = lines
                .iter()
                .filter(|l| line_group(l.target) == key)
                .collect();
            // Largest first; a stable sort keeps equal lines in the server's order.
            of.sort_by_key(|l| std::cmp::Reverse(size(l.amount)));
            Group {
                key,
                subtotal: sum(&of.iter().map(|l| l.amount).collect::<Vec<_>>()),
                lines: of
                    .iter()
                    .map(|l| CardLine {
                        name: line_name(l, name),
                        amount: l.amount.to_string(),
                        share: shares.then(|| percent_of(l.amount, &total)).flatten(),
                        waiting: l.unbacked,
                        changed: l.change.map(|c| Changed {
                            difference: c.difference.to_string(),
                            scheduled: c.scheduled.map(String::from),
                        }),
                        this_account: seen_from.is_some_and(|p| account_of(l.target) == Some(p)),
                    })
                    .collect(),
            }
        })
        .collect();
    Some(Card {
        count: lines.len(),
        groups,
        total_label: if total_sign > 0 {
            format!("Deposited to {account}")
        } else {
            format!("Paid from {account}")
        },
        total,
        title: format!("Split into {} lines", lines.len()),
        sub: None,
        hint: None,
    })
}

/// An amount with its sign as the card shows it: "+$6,250.00" for money in, "−$812.40" (a real
/// minus sign) for money out (`formatMoney` with `signDisplay: "always"`, `typographicMinus`).
pub fn signed(amount: &str, currency: &str) -> String {
    match Amount::parse(amount) {
        Some(a) if a.is_negative() => a.display_in(currency).replacen('-', "\u{2212}", 1),
        Some(a) => format!("+{}", a.display_in(currency)),
        None => "—".into(),
    }
}

/// The same amount in words: "plus $6,250.00", "minus $812.40" (as the app speaks a row's).
pub fn spoken_signed(amount: &str, currency: &str) -> String {
    match Amount::parse(amount) {
        Some(a) if a.is_negative() => a.spoken_in(currency),
        Some(a) if a.is_positive() => format!("plus {}", a.display_in(currency)),
        Some(a) => a.display_in(currency),
        None => "no amount".into(),
    }
}

impl Card {
    /// Several groups: their headings and subtotals show; one group: each line's share instead.
    pub fn grouped(&self) -> bool {
        self.groups.len() > 1
    }

    /// Seen from another account's register: the web's "One line of a split on <account>"
    /// header, with the row's payee, date and line count under it.
    pub fn seen_from_elsewhere(mut self, account: &str, under: &[String]) -> Card {
        self.title = format!("One line of a split on {account}");
        let mut parts: Vec<String> = under.iter().filter(|s| !s.is_empty()).cloned().collect();
        parts.push(format!("{} lines", self.count));
        self.sub = Some(parts.join(" · "));
        self
    }

    pub fn with_hint(mut self, hint: &'static str) -> Card {
        self.hint = Some(hint);
        self
    }

    /// The card in words, for the trigger's accessible name: what the card shows, in its order,
    /// so a screen reader hears the groups and subtotals too ("Split into 3 lines: Income plus
    /// $30.00: Refund plus $30.00; Expenses minus $130.00: …; Paid from Everyday Checking minus
    /// $100.00").
    pub fn spoken(&self, currency: &str) -> String {
        let line = |l: &CardLine| {
            let mut s = format!("{} {}", l.name, spoken_signed(&l.amount, currency));
            if let Some(p) = l.share.filter(|_| !self.grouped()) {
                s.push_str(&format!(", {p}%"));
            }
            if l.this_account {
                s.push_str(", this account");
            }
            if l.waiting {
                s.push_str(&format!(", {WAITING}"));
            }
            s
        };
        let mut parts = Vec::new();
        for g in &self.groups {
            let lines = g.lines.iter().map(line).collect::<Vec<_>>().join(", ");
            if self.grouped() {
                parts.push(format!(
                    "{} {}: {lines}",
                    g.key.title(),
                    spoken_signed(&g.subtotal, currency)
                ));
            } else {
                parts.extend(g.lines.iter().map(line));
            }
        }
        parts.push(format!(
            "{} {}",
            self.total_label,
            spoken_signed(&self.total, currency)
        ));
        let head = match &self.sub {
            Some(sub) => format!("{} ({sub})", self.title),
            None => self.title.clone(),
        };
        format!("{head}: {}", parts.join("; "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(p: &str) -> String {
        match p {
            "income.salary" => "Salary".into(),
            "income.refunds" => "Refunds".into(),
            "expenses.taxes" => "Taxes".into(),
            "expenses.food.groceries" => "Groceries".into(),
            "expenses.home.utilities" => "Utilities".into(),
            "assets.savings" => "Rainy Day Savings".into(),
            "assets.checking" => "Everyday Checking".into(),
            other => other.rsplit('.').next().unwrap_or(other).into(),
        }
    }

    fn l<'a>(target: &'a str, amount: &'a str) -> Line<'a> {
        Line {
            target,
            amount,
            unbacked: false,
            change: None,
        }
    }

    #[test]
    fn a_paycheck_groups_income_expenses_and_transfers_with_subtotals() {
        let lines = [
            l("expenses.taxes", "-812.40"),
            l("income.salary", "6250.00"),
            Line {
                target: "[assets.savings]",
                amount: "-500.00",
                unbacked: true,
                change: None,
            },
            l("income.refunds", "0.5"),
        ];
        let c = card(&lines, "Everyday Checking", None, &names).expect("a card");
        assert_eq!(c.title, "Split into 4 lines");
        assert!(c.grouped());
        let keys: Vec<_> = c.groups.iter().map(|g| g.key).collect();
        assert_eq!(
            keys,
            [GroupKey::Income, GroupKey::Expenses, GroupKey::Transfers]
        );
        assert_eq!(c.groups[0].subtotal, "6250.50");
        assert_eq!(c.groups[0].lines[0].name, "Salary", "largest first");
        assert_eq!(c.groups[2].lines[0].name, "To Rainy Day Savings");
        assert!(c.groups[2].lines[0].waiting);
        assert!(
            c.groups
                .iter()
                .flat_map(|g| &g.lines)
                .all(|l| l.share.is_none())
        );
        assert_eq!(c.total, "4938.10");
        assert_eq!(c.total_label, "Deposited to Everyday Checking");
        assert_eq!(signed(&c.total, "USD"), "+$4,938.10");
        assert_eq!(signed("-812.40", "USD"), "\u{2212}$812.40");
        assert_eq!(
            c.spoken("USD"),
            "Split into 4 lines: Income plus $6,250.50: Salary plus $6,250.00, Refunds plus $0.50; \
             Expenses minus $812.40: Taxes minus $812.40; \
             Transfers minus $500.00: To Rainy Day Savings minus $500.00, waiting for its bank transaction; \
             Deposited to Everyday Checking plus $4,938.10"
        );
    }

    #[test]
    fn one_kind_of_line_shows_each_lines_share() {
        let lines = [
            l("expenses.home.utilities", "-40.00"),
            l("expenses.food.groceries", "-80.00"),
        ];
        let c = card(&lines, "Northwind Rewards Card", None, &names).expect("a card");
        assert!(!c.grouped());
        let shares: Vec<_> = c.groups[0]
            .lines
            .iter()
            .map(|l| (l.name.as_str(), l.share))
            .collect();
        assert_eq!(shares, [("Groceries", Some(67)), ("Utilities", Some(33))]);
        assert_eq!(c.total, "-120.00");
        assert_eq!(c.total_label, "Paid from Northwind Rewards Card");
        assert_eq!(
            c.spoken("USD"),
            "Split into 2 lines: Groceries minus $80.00, 67%; Utilities minus $40.00, 33%; \
             Paid from Northwind Rewards Card minus $120.00"
        );
    }

    #[test]
    fn a_line_against_the_total_hides_the_shares() {
        let lines = [
            l("expenses.food.groceries", "-80.00"),
            l("expenses.home.utilities", "10.00"),
        ];
        let c = card(&lines, "Checking", None, &names).expect("a card");
        assert!(c.groups[0].lines.iter().all(|l| l.share.is_none()));
    }

    #[test]
    fn seen_from_another_account_marks_its_line() {
        let lines = [
            l("expenses.food.groceries", "-60.00"),
            l("[assets.savings]", "-40.00"),
        ];
        let c = card(&lines, "Everyday Checking", Some("assets.savings"), &names)
            .expect("a card")
            .seen_from_elsewhere(
                "Everyday Checking",
                &["Northwind Grocers".into(), "Dec 12, 2026".into()],
            );
        assert_eq!(c.title, "One line of a split on Everyday Checking");
        assert_eq!(
            c.sub.as_deref(),
            Some("Northwind Grocers · Dec 12, 2026 · 2 lines")
        );
        let marked: Vec<_> = c
            .groups
            .iter()
            .flat_map(|g| &g.lines)
            .filter(|l| l.this_account)
            .map(|l| l.name.as_str())
            .collect();
        assert_eq!(marked, ["To Rainy Day Savings"]);
        assert!(
            c.spoken("USD")
                .contains("To Rainy Day Savings minus $40.00, this account")
        );
    }

    #[test]
    fn the_cell_names_the_main_line_running_the_rows_way() {
        let lines = [
            l("expenses.taxes", "-812.40"),
            l("income.salary", "6250.00"),
            l("income.refunds", "12.00"),
        ];
        let (label, all) = summary(&lines, 3, Some("5449.60"), &names, "USD");
        assert_eq!(label, "Salary +2");
        assert_eq!(
            all, "Taxes -$812.40; Salary $6,250.00; Refunds $12.00",
            "every line, in the server's order"
        );
        // No line runs the row's way: the largest line.
        let (label, _) = summary(&lines[..1], 1, Some("5.00"), &names, "USD");
        assert_eq!(label, "Taxes");
        // The lines did not come with the row.
        assert_eq!(
            summary(&[], 4, Some("-1.00"), &names, "USD"),
            ("Split (4)".into(), String::new())
        );
        assert!(card(&[], "Checking", None, &names).is_none());
    }

    #[test]
    fn an_unbacked_account_line_says_it_waits() {
        let lines = [
            l("expenses.food.groceries", "-60.00"),
            Line {
                target: "[assets.savings]",
                amount: "-40.00",
                unbacked: true,
                change: None,
            },
        ];
        let (_, all) = summary(&lines, 2, Some("-100.00"), &names, "USD");
        assert_eq!(
            all,
            "Groceries -$60.00; To Rainy Day Savings -$40.00 (waiting for its bank transaction)"
        );
    }

    #[test]
    fn shares_round_half_up_exactly() {
        assert_eq!(percent_of("587.13", "-1077.13"), Some(55));
        assert_eq!(percent_of("1", "8"), Some(13));
        assert_eq!(percent_of("1", "0"), None);
    }
}
