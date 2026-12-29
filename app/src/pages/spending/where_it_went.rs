//! "Where it went" (the web's `pages/spending/WhereItWent.tsx`): the period's spending by
//! top-level category or by payee, largest first, as the kit's table. By category the rows are
//! the spending chart read's bars (#1333, the same answer the tiles read): each bar's share and
//! change are the server's. A category opens under its own row (the same summary read with the
//! category's path, as the web's `SubCategories`), several at once; the parent's own spending
//! is its own row, "Housing (not in a sub-category)", without a link (its path would list the
//! whole subtree). By payee the rows are `GET /spending/summary?group_by=payee`, each with
//! the server's share and change too (purser#1691).
//!
//! This file is UI-free but for [`table`]: [`categories`] and [`payees`] turn the reads into
//! [`Line`]s, which the unit tests check.

use crate::charts::read::SpendingBar;
use crate::kit::values::{self, Share};
use serde_json::Value;
use std::collections::{BTreeSet, HashMap};

/// The payee group for rows with no payee.
pub const NO_PAYEE: &str = "(none)";
/// Where every expense category lives (the spending total's subtree).
pub const EXPENSES: &str = "expenses";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineKind {
    /// A category or payee.
    Row,
    /// A sentence in place of rows: loading, nothing here, rows left out.
    Note,
    /// The total under the rows.
    Total,
}

/// One line of the table.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    /// Unique in the table (a parent's own row is `"{path}#own"`).
    pub id: String,
    /// The category path or the payee, for opening and the link.
    pub key: String,
    pub name: String,
    pub kind: LineKind,
    pub depth: usize,
    /// It has sub-categories that open under it; `open` says whether they are shown.
    pub children: bool,
    pub open: bool,
    /// The line's parent category (`None` at the top).
    pub parent: Option<String>,
    pub total: Option<String>,
    pub share: Option<Share>,
    pub change: Option<String>,
    /// What its transactions link filters by: `("category", path)` or `("payee", name)`.
    pub link: Option<(&'static str, String)>,
}

impl Line {
    fn row(id: String, key: String, name: String, depth: usize) -> Line {
        Line {
            id,
            key,
            name,
            kind: LineKind::Row,
            depth,
            children: false,
            open: false,
            parent: None,
            total: None,
            share: None,
            change: None,
            link: None,
        }
    }

    fn note(id: String, words: String, depth: usize) -> Line {
        Line {
            kind: LineKind::Note,
            ..Line::row(id, String::new(), words, depth)
        }
    }

    fn total(total: &str) -> Line {
        Line {
            kind: LineKind::Total,
            total: Some(total.to_string()),
            link: Some(("category", EXPENSES.into())),
            ..Line::row("#total".into(), EXPENSES.into(), "Total".into(), 0)
        }
    }

    /// The row in words, for a screen reader: "Food, 20%, $46.30 more than November, $612.48".
    pub fn spoken(&self) -> String {
        let mut parts = vec![self.name.clone()];
        if let Some(s) = &self.share {
            parts.push(s.label.clone());
        }
        if let Some(c) = &self.change {
            parts.push(c.clone());
        }
        if let Some(t) = &self.total {
            parts.push(values::money_spoken(Some(t), "USD"));
        }
        parts.join(", ")
    }
}

fn text<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap_or_default()
}

fn groups(v: &Value) -> &[Value] {
    v["groups"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
}

/// By category: the chart read's bars, each with its sub-categories under it when open.
/// `children` holds the sub-category reads by parent path (absent: still loading).
pub fn categories(
    bars: &[SpendingBar],
    total: &str,
    previous_name: &str,
    open: &BTreeSet<String>,
    children: &HashMap<String, Value>,
) -> Vec<Line> {
    let mut out = Vec::new();
    if bars.is_empty() {
        out.push(Line::note(
            "#empty".into(),
            "No spending in this period.".into(),
            0,
        ));
        return out;
    }
    for bar in bars {
        let mut line = Line::row(bar.key.clone(), bar.key.clone(), bar.name.clone(), 0);
        line.total = Some(bar.total.as_str().to_string());
        line.share = values::share_percent(bar.share_pct.map(i64::from), bar.total.as_str());
        line.change = bar
            .change
            .as_ref()
            .map(|c| values::change(c.as_str(), previous_name));
        line.children = bar.has_children;
        line.open = bar.has_children && open.contains(&bar.key);
        line.link = Some(("category", bar.key.clone()));
        let opened = line.open;
        out.push(line);
        if opened {
            sub_categories(&bar.key, &bar.name, 1, open, children, &mut out);
        }
    }
    out.push(Line::total(total));
    out
}

fn sub_categories(
    parent: &str,
    parent_name: &str,
    depth: usize,
    open: &BTreeSet<String>,
    children: &HashMap<String, Value>,
    out: &mut Vec<Line>,
) {
    let Some(body) = children.get(parent) else {
        out.push(Line::note(
            format!("{parent}#loading"),
            format!("Loading {parent_name} sub-categories…"),
            depth,
        ));
        return;
    };
    let rows = groups(body);
    if rows.is_empty() {
        out.push(Line::note(
            format!("{parent}#empty"),
            format!("Nothing in {parent_name} in this period."),
            depth,
        ));
        return;
    }
    for g in rows {
        let key = text(g, "key").to_string();
        let own = key == parent;
        let name = if own {
            format!("{parent_name} (not in a sub-category)")
        } else {
            text(g, "name").to_string()
        };
        let id = if own {
            format!("{key}#own")
        } else {
            key.clone()
        };
        let mut line = Line::row(id, key.clone(), name.clone(), depth);
        line.parent = Some(parent.to_string());
        line.total = Some(text(g, "total").to_string());
        line.children = !own && g["has_children"] == true;
        line.open = line.children && open.contains(&key);
        line.link = (!own).then(|| ("category", key.clone()));
        let opened = line.open;
        out.push(line);
        if opened {
            sub_categories(&key, &name, depth + 1, open, children, out);
        }
    }
}

/// By payee: the summary's payees, largest first, with the server's share of the grand total and
/// change from the period before. A figure it does not send is left out: a change it does not
/// know, and both from a server older than them (2026.12.9).
pub fn payees(data: &Value, previous_name: &str) -> Vec<Line> {
    let rows = groups(data);
    let mut out = Vec::new();
    if rows.is_empty() {
        out.push(Line::note(
            "#empty".into(),
            "No spending in this period.".into(),
            0,
        ));
        return out;
    }
    let grand = text(data, "grand_total");
    for g in rows {
        let key = text(g, "key").to_string();
        let none = key == NO_PAYEE;
        let name = if none {
            "No payee".to_string()
        } else {
            text(g, "name").to_string()
        };
        let total = text(g, "total");
        let mut line = Line::row(key.clone(), key.clone(), name, 0);
        line.total = Some(total.to_string());
        line.share = values::share_percent(g["share_pct"].as_i64(), total);
        line.change = g["change"]
            .as_str()
            .map(|c| values::change(c, previous_name));
        line.link = (!none).then_some(("payee", key));
        out.push(line);
    }
    let more = data["group_count"].as_i64().unwrap_or(0) - rows.len() as i64;
    if data["truncated"] == true && more > 0 {
        out.push(Line::note(
            "#more".into(),
            format!(
                "The {} largest payees are shown; {more} more {} in the total.",
                rows.len(),
                if more == 1 { "is" } else { "are" }
            ),
            0,
        ));
    }
    out.push(Line::total(grand));
    out
}

/// The line ← goes to from `ix`: its parent row.
pub fn parent_of(lines: &[Line], ix: usize) -> Option<usize> {
    let parent = lines.get(ix)?.parent.as_deref()?;
    lines
        .iter()
        .position(|l| l.kind == LineKind::Row && l.id == parent)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn bars() -> Vec<SpendingBar> {
        serde_json::from_value(json!([
            {"key":"expenses.housing","name":"Housing","has_children":true,"total":"3073.58",
             "share_pct":58,"transaction_count":3,"previous":"2626.09","change":"447.49"},
            {"key":"expenses.groceries","name":"Groceries","has_children":false,"total":"251.35",
             "share_pct":0,"transaction_count":4,"previous":"251.35","change":"0.00"},
            {"key":"expenses.gifts","name":"Gifts","total":"10.00","share_pct":null,
             "transaction_count":1}
        ]))
        .unwrap()
    }

    #[test]
    fn categories_open_in_place_with_their_own_row() {
        let mut open = BTreeSet::new();
        let closed = categories(&bars(), "3334.93", "November", &open, &HashMap::new());
        let names: Vec<&str> = closed.iter().map(|l| l.name.as_str()).collect();
        assert_eq!(names, ["Housing", "Groceries", "Gifts", "Total"]);
        assert_eq!(closed[0].share.as_ref().unwrap().label, "58%");
        assert_eq!(
            closed[0].change.as_deref(),
            Some("$447.49 more than November")
        );
        assert_eq!(closed[1].share.as_ref().unwrap().label, "<1%");
        assert_eq!(closed[1].change.as_deref(), Some("the same as November"));
        assert_eq!(closed[2].share, None);
        assert_eq!(closed[2].change, None);
        assert!(closed[0].children && !closed[0].open);
        assert_eq!(closed[3].kind, LineKind::Total);
        assert_eq!(
            closed[0].spoken(),
            "Housing, 58%, $447.49 more than November, $3,073.58"
        );

        open.insert("expenses.housing".into());
        let loading = categories(&bars(), "3334.93", "November", &open, &HashMap::new());
        assert_eq!(loading[1].kind, LineKind::Note);
        assert_eq!(loading[1].name, "Loading Housing sub-categories…");

        let children = HashMap::from([(
            "expenses.housing".to_string(),
            json!({"groups":[
                {"key":"expenses.housing","name":"Housing","total":"2300.00","has_children":false},
                {"key":"expenses.housing.interest","name":"Mortgage interest","total":"773.58",
                 "has_children":false}
            ]}),
        )]);
        let lines = categories(&bars(), "3334.93", "November", &open, &children);
        assert_eq!(lines[1].name, "Housing (not in a sub-category)");
        assert_eq!(lines[1].id, "expenses.housing#own");
        assert_eq!(lines[1].link, None);
        assert_eq!(lines[1].depth, 1);
        assert_eq!(
            lines[2].link,
            Some(("category", "expenses.housing.interest".into()))
        );
        assert_eq!(parent_of(&lines, 2), Some(0));
        assert_eq!(parent_of(&lines, 0), None);

        let empty = HashMap::from([("expenses.housing".to_string(), json!({"groups":[]}))]);
        let lines = categories(&bars(), "3334.93", "November", &open, &empty);
        assert_eq!(lines[1].name, "Nothing in Housing in this period.");
    }

    #[test]
    fn no_bars_say_why() {
        let lines = categories(&[], "0", "November", &BTreeSet::new(), &HashMap::new());
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].name, "No spending in this period.");
    }

    #[test]
    fn payees_with_shares_changes_and_what_was_left_out() {
        let data = json!({"grand_total":"200.00","group_count":4,"truncated":true,"groups":[
            {"key":"Corner Grocer","name":"Corner Grocer","total":"150.00","share_pct":75,
             "previous":"170.00","change":"-20.00"},
            {"key":"(none)","name":"(none)","total":"0.40","share_pct":0,
             "previous":null,"change":null}
        ]});
        let lines = payees(&data, "November");
        assert_eq!(lines[0].share.as_ref().unwrap().label, "75%");
        assert_eq!(
            lines[0].change.as_deref(),
            Some("$20.00 less than November")
        );
        assert_eq!(lines[0].link, Some(("payee", "Corner Grocer".into())));
        assert_eq!(lines[1].name, "No payee");
        assert_eq!(lines[1].share.as_ref().unwrap().label, "<1%");
        // A change the server does not know (its earlier list was cut short) is not shown.
        assert_eq!(lines[1].change, None);
        assert_eq!(lines[1].link, None);
        assert_eq!(
            lines[2].name,
            "The 2 largest payees are shown; 2 more are in the total."
        );
        assert_eq!(lines[3].kind, LineKind::Total);
    }

    #[test]
    fn a_server_without_payee_shares_still_lists_the_payees() {
        // 2026.12.9 sends neither figure: the name, the amount and the link stand alone.
        let data = json!({"grand_total":"200.00","group_count":1,"truncated":false,"groups":[
            {"key":"Corner Grocer","name":"Corner Grocer","total":"200.00"}
        ]});
        let lines = payees(&data, "November");
        assert_eq!((&lines[0].share, &lines[0].change), (&None, &None));
        assert_eq!(lines[0].spoken(), "Corner Grocer, $200.00");
        assert_eq!(lines[0].link, Some(("payee", "Corner Grocer".into())));
        assert_eq!(lines[1].kind, LineKind::Total);
    }
}
