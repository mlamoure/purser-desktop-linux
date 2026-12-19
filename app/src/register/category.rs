//! The category picker's options (the web's `CategorySelect`), UI-free so every form shares
//! them: the register's category cell, Add transaction, the split editor and, later, Needs
//! attention's edit-then-accept forms (issue #26).
//!
//! The value is what the API takes: a category path, `[account path]` for a transfer to that
//! account, or [`SECURITIES_TRADE`]. The words are names: a category under its group ("Food &
//! drink › Groceries", the web's option groups as one list), "Securities trade", "Transfer to
//! Savings" (or "Transfer from Savings" on money in). Transfer targets include hidden accounts
//! but not closed or virtual ones, nor the register's own.

use super::rows::{Names, SECURITIES_TRADE, transfer_label};
use super::wire::Named;
use crate::bills::rows::path_leaf_label;
use std::collections::{HashMap, HashSet};

/// What the picker offers.
#[derive(Clone, Copy, Debug, Default)]
pub struct Offer {
    /// Money in: transfer targets read "Transfer from X".
    pub credit: bool,
    /// Offer "Securities trade" (a brokerage register fed by the feed).
    pub securities_trade: bool,
    /// Offer transfer targets.
    pub transfers: bool,
}

/// (value, words) for each option, with the current value first when no list has it (a
/// closed account's transfer, a category still loading), named from its path.
pub fn options(
    categories: &[Named],
    accounts: &[Named],
    account_path: &str,
    value: &str,
    offer: Offer,
) -> Vec<(String, String)> {
    let by_path: HashMap<&str, &Named> = categories.iter().map(|c| (c.path.as_str(), c)).collect();
    let parent = |p: &str| {
        p.rsplit_once('.')
            .map(|(a, _)| a.to_string())
            .unwrap_or_default()
    };
    let has_children: HashSet<String> = categories
        .iter()
        .map(|c| parent(&c.path))
        .filter(|p| by_path.contains_key(p.as_str()))
        .collect();
    let name = |p: &str| {
        by_path
            .get(p)
            .map(|c| c.name.clone())
            .unwrap_or_else(|| path_leaf_label(p))
    };
    // A group's label: the head's name, with its ancestors below the root ("Housing › Repairs").
    let group_label = |head: &str| {
        let parts: Vec<&str> = head.split('.').collect();
        if parts.len() == 1 {
            return name(head);
        }
        (1..parts.len())
            .map(|i| name(&parts[..=i].join(".")))
            .collect::<Vec<_>>()
            .join(" › ")
    };
    let mut out = Vec::new();
    if value.is_empty() {
        out.push((String::new(), "—".to_string()));
    }
    for c in categories {
        let head_of_own =
            has_children.contains(&c.path) || !by_path.contains_key(parent(&c.path).as_str());
        let label = if head_of_own {
            group_label(&c.path)
        } else {
            format!("{} › {}", group_label(&parent(&c.path)), c.name)
        };
        out.push((c.path.clone(), label));
    }
    if offer.securities_trade {
        out.push((SECURITIES_TRADE.to_string(), "Securities trade".into()));
    }
    if offer.transfers {
        for a in accounts
            .iter()
            .filter(|a| a.path != account_path && a.closed_at.is_none() && !a.is_virtual)
        {
            out.push((
                format!("[{}]", a.path),
                transfer_label(&a.name, offer.credit),
            ));
        }
    }
    if !value.is_empty() && !out.iter().any(|(v, _)| v == value) {
        let names = Names::default();
        out.insert(
            0,
            (value.to_string(), names.value_label(value, offer.credit)),
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn n(path: &str, name: &str) -> Named {
        Named {
            id: path.into(),
            name: name.into(),
            path: path.into(),
            ..Named::default()
        }
    }

    #[test]
    fn categories_read_under_their_group_and_transfers_by_account() {
        let cats = [
            n("expenses", "Expenses"),
            n("expenses.food", "Food & drink"),
            n("expenses.food.groceries", "Groceries"),
            n("expenses.rent", "Rent"),
        ];
        let accts = [
            n("assets.checking", "Everyday Checking"),
            n("assets.savings", "Rainy Day Savings"),
            Named {
                closed_at: Some("2026-01-01".into()),
                ..n("assets.old", "Old")
            },
        ];
        let o = options(
            &cats,
            &accts,
            "assets.checking",
            "expenses.rent",
            Offer {
                credit: true,
                transfers: true,
                ..Offer::default()
            },
        );
        let words: Vec<&str> = o.iter().map(|(_, w)| w.as_str()).collect();
        assert_eq!(
            words,
            [
                "Expenses",
                "Food & drink",
                "Food & drink › Groceries",
                "Expenses › Rent",
                "Transfer from Rainy Day Savings"
            ]
        );
        // A value no list has is kept, named from its path.
        let o = options(
            &cats,
            &accts,
            "assets.checking",
            "[assets.old]",
            Offer::default(),
        );
        assert_eq!(o[0], ("[assets.old]".into(), "Transfer to Old".into()));
        // An empty value offers "—" first.
        assert_eq!(options(&cats, &[], "x", "", Offer::default())[0].1, "—");
    }
}
