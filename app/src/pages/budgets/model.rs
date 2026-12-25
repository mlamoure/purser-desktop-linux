//! The server owns pacing, variances and forecasts. These helpers only prepare edits and say
//! the server's figures in the web's words (`pages/budgets/model.ts`, `LinesTable.tsx`).
use crate::{
    kit::{controls::Tone, values},
    money::Amount,
    pages::spending::shared::{list, txt},
};
use chrono::{Datelike, NaiveDate};
use serde_json::{Value, json};

pub fn valid(text: &str) -> bool {
    Amount::parse(text).is_some_and(|v| !v.is_negative())
}

pub fn first(period: &str, start: NaiveDate) -> String {
    if period == "yearly" {
        format!("{:04}-01-01", start.year())
    } else {
        start.to_string()
    }
}

#[derive(Clone, Copy)]
pub struct View {
    pub month: NaiveDate,
    pub today: NaiveDate,
    pub year: bool,
    pub from_start: bool,
    pub starts: NaiveDate,
}
impl View {
    pub(super) fn effective(&self, period: &str) -> Option<String> {
        let start = first(period, self.starts);
        if self.from_start {
            return Some(start);
        }
        if self.month.year() == self.today.year()
            && (self.year || self.month.month() == self.today.month())
        {
            return None;
        }
        let day = if self.year || period == "yearly" {
            first("yearly", self.month)
        } else {
            self.month.to_string()
        };
        Some(day.max(start))
    }
    /// Edit the version in effect at the *start* of the chosen period. For
    /// current-period and retrospective edits use the server's current line.
    pub fn shown<'a>(&self, line: &'a Value) -> &'a Value {
        if !self.from_start
            && let Some(day) = self.effective(txt(line, "period"))
            && let Some(v) = list(&line["versions"])
                .iter()
                .filter(|v| txt(v, "effective_from") <= day.as_str())
                .max_by_key(|v| txt(v, "effective_from"))
            && !v["amount"].is_null()
        {
            return v;
        }
        line
    }
    /// A single month is a version plus a restoration in the same server
    /// batch. A scheduled change at the boundary already does the restoration.
    pub fn single_month(&self, line: &Value, amount: &str) -> Option<Vec<Value>> {
        if self.year || self.from_start || self.month < self.starts || line["period"] != "monthly" {
            return None;
        }
        let start = self.month.to_string();
        let next = self.month.checked_add_months(chrono::Months::new(1))?;
        if next.year() > 9999 {
            return None;
        }
        let next = next.to_string();
        let versions = list(&line["versions"]);
        let previous = versions
            .iter()
            .filter(|v| txt(v, "effective_from") <= start.as_str())
            .max_by_key(|v| txt(v, "effective_from"))?;
        if previous["period"] != "monthly" || previous["amount"].is_null() {
            return None;
        }
        let mut changes = vec![json!({"category":line["category"],"period":"monthly",
            "effective_from":start,"amount":amount,"month_amounts":null,"remove":false})];
        if !versions.iter().any(|v| v["effective_from"] == next) {
            changes.push(json!({"category":line["category"],"period":"monthly",
                "effective_from":next,"amount":previous["amount"],
                "month_amounts":previous["month_amounts"],"remove":false}));
        }
        Some(changes)
    }

    pub fn removal(&self, category: &str, period: &str, next_year: bool) -> Value {
        let mut item = json!({"category":category,"remove":true});
        if next_year {
            item["effective_from"] = json!(format!("{:04}-01-01", self.month.year() + 1));
        } else if let Some(date) = self.effective(period) {
            item["effective_from"] = json!(date);
        }
        item
    }
    pub fn entries(&self, line: &Value, amount: &str, seasonal: Option<Value>) -> Vec<Value> {
        let period = txt(line, "period");
        let mut item = json!({"category":line["category"],"amount":amount,"remove":false});
        if line["effective_from"].is_null() || self.from_start {
            item["period"] = json!(period);
        }
        if let Some(months) = seasonal {
            item["month_amounts"] = months;
        }
        if let Some(day) = self.effective(period) {
            item["effective_from"] = json!(day);
        }
        if !self.from_start || line["effective_from"].is_null() {
            return vec![item];
        }
        // Rewriting history stops at the most recent monthly/yearly switch. Keep
        // any later versions and leave existing seasonal amounts alone by default.
        let mut versions: Vec<_> = list(&line["versions"])
            .iter()
            .filter(|v| txt(v, "effective_from") <= txt(line, "effective_from"))
            .collect();
        if versions.is_empty() {
            versions.push(line);
        }
        versions.sort_by_key(|v| txt(v, "effective_from"));
        let start = versions
            .iter()
            .rposition(|v| txt(v, "period") != period)
            .map_or(0, |i| i + 1);
        let run: Vec<_> = versions[start..]
            .iter()
            .filter(|v| !v["amount"].is_null())
            .collect();
        let mut entries = Vec::new();
        if start == 0
            && run
                .first()
                .is_some_and(|v| txt(v, "effective_from") > txt(&item, "effective_from"))
        {
            let mut initial = item.clone();
            if item.get("month_amounts").is_none()
                && period == "monthly"
                && !run[0]["month_amounts"].is_null()
            {
                initial["month_amounts"] = run[0]["month_amounts"].clone();
            }
            entries.push(initial);
        }
        for v in run {
            let mut change = item.clone();
            change["effective_from"] = v["effective_from"].clone();
            entries.push(change);
        }
        if entries.is_empty() {
            entries.push(item);
        }
        entries
    }
}

// ---------------------------------------------------------------------------------------------
// Words (the web's `model.ts` and `LinesTable.tsx`)
// ---------------------------------------------------------------------------------------------

/// "2026-11-17" or "2026-11" as "November 2026".
pub fn month_label(day: &str) -> String {
    values::month(day.get(..7).unwrap_or(day))
}

/// "Monthly", "Yearly".
pub fn period_words(period: &str) -> &'static str {
    if period == "yearly" {
        "Yearly"
    } else {
        "Monthly"
    }
}

/// A line's state in words and its tone, or none when there is nothing to say. Income reads the
/// other way round: more received than planned is good news, never an overage.
pub fn state_label(line: &Value) -> Option<(&'static str, Tone)> {
    let (state, kind) = (txt(line, "state"), txt(line, "kind"));
    match state {
        "above_plan" => Some(("Above plan", Tone::Positive)),
        _ if kind == "income" => None,
        "over" => Some(("Over", Tone::Negative)),
        "projected_over" => Some(("Projected over", Tone::Warning)),
        _ => None,
    }
}

/// A variance (budget less actual) as its word: spending under or over, income below or above
/// plan.
pub fn variance_word(variance: &str, kind: &str) -> &'static str {
    match (values::sign(variance), kind == "income") {
        (0, _) => "on budget",
        (1, true) => "below plan",
        (_, true) => "above plan",
        (1, false) => "under",
        _ => "over",
    }
}

/// The Year to date cell: "On budget", "$30.62 over"; and whether it is over (the negative
/// colour).
pub fn ytd_label(line: &Value) -> Option<(String, bool)> {
    let variance = line["ytd"]["variance"].as_str()?;
    let word = variance_word(variance, txt(line, "kind"));
    let words = if values::sign(variance) == 0 {
        "On budget".to_string()
    } else {
        let abs = variance.trim_start_matches('-');
        format!("{} {word}", values::money(Some(abs), "USD"))
    };
    Some((words, word == "over"))
}

/// What a row says under its name: a carve-out, or counting only part of the period.
pub fn line_notes(
    line: &Value,
    start: &str,
    end: &str,
    name: &dyn Fn(&str) -> String,
) -> Vec<String> {
    let mut notes = Vec::new();
    if let Some(from) = line["carved_from"].as_str() {
        notes.push(format!("Judged on its own, apart from {}", name(from)));
    }
    let out: Vec<String> = list(&line["carved_out"])
        .iter()
        .filter_map(|p| p.as_str())
        .map(name)
        .collect();
    if !out.is_empty() {
        notes.push(format!("Leaves out {}", out.join(", ")));
    }
    if let Some(from) = line["covered_from"].as_str() {
        let from = (from > start).then(|| format!("from {}", month_label(from)));
        let to = line["covered_to"]
            .as_str()
            .filter(|to| *to < end)
            .map(|to| format!("to {}", month_label(to)));
        let span: Vec<String> = from.into_iter().chain(to).collect();
        notes.push(format!("Counts {} only", span.join(" ")));
    }
    notes
}

/// A refusal naming a batch line ("line 1 (expenses.dining): …") with the category's name.
pub fn line_error_text(detail: &str, name: &dyn Fn(&str) -> String) -> String {
    if let Some(rest) = detail.strip_prefix("line ")
        && let Some((_, rest)) = rest.split_once(" (")
        && let Some((path, words)) = rest.split_once("): ")
    {
        return format!("{}: {words}", name(path));
    }
    detail.to_string()
}

/// The basis of a suggested amount, in words.
pub fn basis_label(basis: &str) -> String {
    if let Some(n) = basis
        .strip_prefix("annualized_from_")
        .and_then(|r| r.strip_suffix("_months"))
    {
        return format!("{n} month{}, as a year", if n == "1" { "" } else { "s" });
    }
    match basis {
        "median_month" => "a typical month".into(),
        "scheduled_monthly_equivalent" => "scheduled bills".into(),
        "trailing_12_months" => "the last 12 months".into(),
        other => values::humanize(other),
    }
}

/// One row of the lines table, in category-tree order.
#[derive(Clone, Debug, PartialEq)]
pub enum TreeRow {
    /// A heading for top-most lines that share a parent category below the root.
    Group(String),
    /// A line (index into the section's lines) and its depth.
    Line(usize, usize),
    /// A parent's remainder: "Everything else in Dining".
    Rest(usize, usize),
}

fn parent_path(path: &str) -> &str {
    path.rsplit_once('.').map_or("", |(p, _)| p)
}

/// The status rows as the table shows them (the web's `treeRows`): each top-most line followed
/// by its sub-allocations and then its "everything else" row; a run of top-most lines under
/// the same parent category below the root gets that category as a heading.
pub fn tree_rows(lines: &[Value]) -> Vec<TreeRow> {
    let mut order: Vec<usize> = (0..lines.len()).collect();
    order.sort_by(|a, b| txt(&lines[*a], "category").cmp(txt(&lines[*b], "category")));
    let children = |parent: Option<&str>| -> Vec<usize> {
        order
            .iter()
            .copied()
            .filter(|&i| lines[i]["parent"].as_str() == parent)
            .collect()
    };
    fn walk(
        i: usize,
        depth: usize,
        lines: &[Value],
        children: &dyn Fn(Option<&str>) -> Vec<usize>,
        rows: &mut Vec<TreeRow>,
    ) {
        rows.push(TreeRow::Line(i, depth));
        for c in children(Some(txt(&lines[i], "category"))) {
            walk(c, depth + 1, lines, children, rows);
        }
        if !lines[i]["everything_else"].is_null() {
            rows.push(TreeRow::Rest(i, depth + 1));
        }
    }
    let mut rows = Vec::new();
    let mut group: Option<String> = None;
    for i in children(None) {
        let parent = parent_path(txt(&lines[i], "category"));
        let heading = parent.contains('.').then(|| parent.to_string());
        if heading.is_some() && heading != group {
            rows.push(TreeRow::Group(heading.clone().unwrap_or_default()));
        }
        group = heading.clone();
        walk(
            i,
            usize::from(heading.is_some()),
            lines,
            &children,
            &mut rows,
        );
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    fn view() -> View {
        View {
            month: "2025-03-01".parse().unwrap(),
            today: "2026-12-12".parse().unwrap(),
            starts: "2025-02-01".parse().unwrap(),
            year: false,
            from_start: false,
        }
    }
    #[test]
    fn month_only_preserves_seasonal_and_scheduled_targets() {
        let mut v = view();
        v.month = "2025-12-01".parse().unwrap();
        let mut line = json!({"period":"monthly","category":"expenses.food","versions":[
            {"effective_from":"2025-09-01","period":"monthly","amount":"300.01",
             "month_amounts":[null,null,null,null,null,null,null,null,null,null,null,"340.00"]}
        ]});
        let changes = v.single_month(&line, "395").unwrap();
        assert_eq!(changes[0]["effective_from"], "2025-12-01");
        assert_eq!(changes[0]["amount"], "395");
        assert!(changes[0]["month_amounts"].is_null());
        assert_eq!(changes[1]["effective_from"], "2026-01-01");
        assert_eq!(changes[1]["amount"], "300.01");
        assert_eq!(changes[1]["month_amounts"][11], "340.00");
        line["versions"]
            .as_array_mut()
            .unwrap()
            .push(json!({"effective_from":"2026-01-01","period":"yearly","amount":"3600"}));
        assert_eq!(v.single_month(&line, "395").unwrap().len(), 1);
        v.year = true;
        assert!(v.single_month(&line, "395").is_none());
    }
    #[test]
    fn yearly_editor_uses_january_not_december() {
        let mut v = view();
        let line = json!({"amount":"80","period":"monthly","versions":[
            {"effective_from":"2025-02-01","amount":"45"},
            {"effective_from":"2025-03-01","amount":"75"},
            {"effective_from":"2025-12-01","amount":"80"}
        ]});
        assert_eq!(v.shown(&line)["amount"], "75");
        v.year = true;
        assert_eq!(v.shown(&line)["amount"], "45");
        v.from_start = true;
        assert_eq!(v.shown(&line)["amount"], "80");
    }
    #[test]
    fn edits_respect_the_period_and_start() {
        let mut v = view();
        assert_eq!(v.effective("monthly").as_deref(), Some("2025-03-01"));
        assert_eq!(v.effective("yearly").as_deref(), Some("2025-01-01"));
        v.year = true;
        assert_eq!(v.effective("monthly").as_deref(), Some("2025-02-01"));
        assert_eq!(
            v.removal("expenses.food", "yearly", true)["effective_from"],
            "2026-01-01"
        );
        v.month = v.today;
        assert_eq!(v.effective("yearly"), None);
    }
    #[test]
    fn restating_stops_at_a_period_change_and_keeps_scheduled_edits() {
        let mut v = view();
        v.from_start = true;
        let line = json!({"category":"expenses.food","effective_from":"2027-04-01","period":"monthly","versions":[
            {"effective_from":"2025-01-01","period":"yearly","amount":"3000"},
            {"effective_from":"2027-01-01","period":"monthly","amount":"123"},
            {"effective_from":"2027-04-01","period":"monthly","amount":"100"},
            {"effective_from":"2028-01-01","period":"monthly","amount":"99"}
        ]});
        let batch = v.entries(&line, "100.05", None);
        assert_eq!(batch.len(), 2);
        assert_eq!(batch[0]["effective_from"], "2027-01-01");
        assert_eq!(batch[1]["amount"], "100.05");
        assert!(batch[0].get("month_amounts").is_none());
        assert_eq!(
            v.entries(&line, "0", Some(Value::Null))[1].get("month_amounts"),
            Some(&Value::Null)
        );
        assert!(!valid("-1.00"));
    }

    #[test]
    fn states_and_variances_in_words() {
        let over = json!({"state":"over","kind":"expense"});
        assert_eq!(state_label(&over).map(|s| s.0), Some("Over"));
        let income = json!({"state":"over","kind":"income"});
        assert_eq!(state_label(&income), None);
        assert_eq!(
            state_label(&json!({"state":"above_plan","kind":"income"})).map(|s| s.0),
            Some("Above plan")
        );
        let ytd = json!({"kind":"expense","ytd":{"variance":"-30.62"}});
        assert_eq!(ytd_label(&ytd), Some(("$30.62 over".into(), true)));
        let even = json!({"kind":"expense","ytd":{"variance":"0.00"}});
        assert_eq!(ytd_label(&even), Some(("On budget".into(), false)));
        assert_eq!(variance_word("12.00", "income"), "below plan");
        assert_eq!(
            basis_label("annualized_from_6_months"),
            "6 months, as a year"
        );
        assert_eq!(basis_label("median_month"), "a typical month");
    }

    #[test]
    fn notes_say_what_a_line_counts() {
        let name = |p: &str| p.rsplit('.').next().unwrap_or(p).to_string();
        let line = json!({"covered_from":"2026-03-01","carved_from":"expenses.dining"});
        assert_eq!(
            line_notes(&line, "2026-01-01", "2026-12-31", &name),
            [
                "Judged on its own, apart from dining",
                "Counts from March 2026 only"
            ]
        );
        assert_eq!(
            line_error_text(
                "line 1 (expenses.coffee): amount must be zero or more",
                &name
            ),
            "coffee: amount must be zero or more"
        );
    }

    #[test]
    fn rows_follow_the_category_tree() {
        let lines = vec![
            json!({"category":"expenses.dining.coffee","parent":"expenses.dining"}),
            json!({"category":"expenses.dining","parent":null,"everything_else":{"budget":"65"}}),
            json!({"category":"expenses.home.utilities","parent":null}),
            json!({"category":"expenses.home.repairs","parent":null}),
        ];
        assert_eq!(
            tree_rows(&lines),
            vec![
                TreeRow::Line(1, 0),
                TreeRow::Line(0, 1),
                TreeRow::Rest(1, 1),
                TreeRow::Group("expenses.home".into()),
                TreeRow::Line(3, 1),
                TreeRow::Line(2, 1),
            ]
        );
    }
}
