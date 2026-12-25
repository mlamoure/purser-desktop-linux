//! What Import says, in the web's words (`pages/import/model.ts`, `FileStep.tsx`,
//! `AccountsStep.tsx`, `CategoriesStep.tsx`, `ReviewStep.tsx`, `ResultStep.tsx`). UI-free.
use crate::kit::{notice, values};
use crate::net::NetError;
use serde_json::Value;

pub const DEFAULT_ACCOUNT: &str = "__default__";

fn s<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or_default()
}

fn arr(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}

fn n(v: u64) -> String {
    let digits = v.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// "1 row", "1,204 rows".
pub fn count(v: u64, one: &str, many: &str) -> String {
    format!("{} {}", n(v), if v == 1 { one } else { many })
}

/// A file account's name as the lists show it.
pub fn account_label(name: &str) -> &str {
    if name == DEFAULT_ACCOUNT {
        "The file's rows"
    } else {
        name
    }
}

/// A refused file: its title, what to do, and the server's own text for "Show details".
#[derive(Debug, PartialEq)]
pub struct Problem {
    pub title: String,
    pub advice: String,
    pub detail: String,
}

pub fn size(v: u64) -> String {
    let units = ["bytes", "KB", "MB", "GB"];
    let mut value = v as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < units.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if value >= 100.0 || unit == 0 {
        format!("{} {}", value.round(), units[unit])
    } else {
        format!("{} {}", (value * 10.0).round() / 10.0, units[unit])
    }
}

/// The server's code and words for a refusal; a `detail` that is plain text is its words.
fn said(body: &str) -> notice::Detail {
    notice::server_detail(body).unwrap_or_else(|| notice::Detail {
        code: None,
        message: body.trim().into(),
    })
}

/// What a refused file means, from the answer's status and `detail.code` (the web's
/// `fileProblem`); a failure without an answer says what to check.
pub fn file_problem(e: &NetError, quicken: bool) -> Problem {
    let (status, body) = match e {
        NetError::Status(status, body) => (*status, body.as_str()),
        other => {
            let (sentence, raw) = crate::kit::notice::error_sentence(other);
            return Problem {
                title: "Purser could not read the file".into(),
                advice: sentence,
                detail: raw,
            };
        }
    };
    if notice::must_sign_in_again(e) {
        return Problem {
            title: "Purser could not read the file".into(),
            advice: notice::SIGN_IN_AGAIN.into(),
            detail: String::new(),
        };
    }
    let notice::Detail { code, message } = said(body);
    let code = code.as_deref();
    let problem = |title: &str, advice: &str| Problem {
        title: title.into(),
        advice: advice.into(),
        detail: message.clone(),
    };
    if status == 413 {
        let size = message
            .split("limit is ")
            .nth(1)
            .and_then(|rest| rest.split(' ').next())
            .and_then(|digits| digits.parse::<u64>().ok())
            .map(|limit| format!("The limit is {}. ", size(limit)))
            .unwrap_or_default();
        let advice = if quicken {
            format!(
                "{size}Import it on the machine Purser runs on with purser import-quicken, or ask whoever runs Purser to raise PURSER_QUICKEN_MAX_FILE_BYTES."
            )
        } else {
            format!(
                "{size}Export a shorter range of dates or one account at a time, or ask whoever runs Purser to raise PURSER_MAX_REQUEST_BYTES."
            )
        };
        return Problem {
            title: "This file is larger than this Purser accepts".into(),
            advice,
            detail: String::new(),
        };
    }
    match code.or((status == 503).then_some("unavailable")) {
        Some("in_use") => problem(
            "Quicken still has this file open",
            "Purser reads a file only when Quicken has finished writing it. Quit Quicken, copy the .quicken file again, and choose its data file here.",
        ),
        Some("not_quicken" | "not_a_database") => problem(
            "This is not a Quicken for Mac data file",
            "Choose the file named data inside the .quicken package, or a QIF or CSV file.",
        ),
        Some("unsupported_schema") => problem(
            "This Quicken version's file is not one Purser can read yet",
            "",
        ),
        Some("damaged") => problem(
            "The file is damaged",
            "Open it in Quicken, use File › Validate, quit, and try again.",
        ),
        Some("too_large") => problem(
            "Reading this file needs more memory or time than this Purser allows",
            "Import it with purser import-quicken on the machine Purser runs on.",
        ),
        Some("unavailable") => Problem {
            title: "Purser could not start reading the file".into(),
            advice: "Try again in a minute.".into(),
            detail: String::new(),
        },
        _ => Problem {
            title: "This file cannot be imported as it is".into(),
            advice: String::new(),
            detail: if message.is_empty() {
                format!("The server answered {status}.")
            } else {
                message
            },
        },
    }
}

/// A commit that failed: whether the connection dropped (the import may have finished) or
/// Purser refused it, and the sentence.
pub fn commit_problem(e: &NetError) -> (&'static str, String) {
    match e {
        NetError::Status(400..=499, _) if notice::must_sign_in_again(e) => {
            ("Purser refused this import", notice::SIGN_IN_AGAIN.into())
        }
        NetError::Status(400..=499, body) => {
            let mut message = said(body).message;
            if message.is_empty() {
                message = "Check the choices and preview again.".into();
            }
            ("Purser refused this import", message)
        }
        _ => (
            "The connection dropped",
            "The connection dropped before Purser answered. The import may have finished: running it again adds nothing, so look at the accounts or preview again.".into(),
        ),
    }
}

/// Why a file account needs the person, or none (the web's `accountNeed`). `"cutoff"` marks a
/// feed account whose cutoff leaves money out.
pub fn account_need(row: &Value, suggested: &Value) -> Option<String> {
    let name = s(row, "name");
    let existing = &row["existing_account"];
    let transactions = row["transactions"].as_u64().unwrap_or(0);
    if existing["review"] == true {
        let path = s(existing, "path");
        if existing["closed"] == true {
            return Some(format!(
                "A Purser account named alike, {path}, is closed and takes no new rows. Reopen it to import into it, create another account, or leave this one out."
            ));
        }
        return Some(format!(
            "A Purser account named alike, {path}, is open; this one is {}. Same account?",
            if row["closed"] == true {
                "closed"
            } else {
                "open"
            }
        ));
    }
    if row["suggested_type"].is_null()
        && row.get("quicken_type").is_some()
        && transactions > 0
        && existing.is_null()
    {
        return Some(format!(
            "Quicken's type \u{201c}{}\u{201d} has no Purser match. Choose a type, or leave it out.",
            s(row, "quicken_type")
        ));
    }
    if name == DEFAULT_ACCOUNT {
        return Some("The file names no account. Choose where its rows go.".into());
    }
    let investment = row["investment"] == true;
    if suggested.get(name).is_some_and(Value::is_null) && transactions > 0 && !investment {
        return Some("Left out for now: another account of the file takes its suggested path. Choose where it goes.".into());
    }
    if suggested.is_object()
        && suggested.get(name).is_none()
        && transactions > 0
        && !investment
        && row["transfers_only"] != true
    {
        return Some(
            "No account path can be made from its name. Choose an account, or leave it out.".into(),
        );
    }
    let check = &row["cutoff_check"];
    if check.is_object() && check["file_balance"] != check["ledger_balance"] {
        return Some("cutoff".into());
    }
    None
}

/// The account table's groups, in the web's order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Group {
    Needs,
    Create,
    Matched,
    Out,
}

impl Group {
    pub fn title(self) -> &'static str {
        match self {
            Group::Needs => "Needs you",
            Group::Create => "Will be created",
            Group::Matched => "Matches an account you have",
            Group::Out => "Left out",
        }
    }
}

/// Where an account sits, from its need and its chosen target (`""` none, `skip`, `create`, a
/// path).
pub fn account_group(need: bool, target: &str) -> Group {
    match target {
        _ if need => Group::Needs,
        "" | "skip" => Group::Out,
        "create" => Group::Create,
        _ => Group::Matched,
    }
}

/// A Quicken account's span of history: "2014 to Dec 2026", or the closing year when closed.
pub fn span(row: &Value) -> String {
    let Some(first) = row["first_date"].as_str() else {
        return values::MISSING.into();
    };
    let last = s(row, "last_date");
    let end = if row["closed"] == true {
        last.get(..4).unwrap_or(last).to_string()
    } else {
        values::short_month(last.get(..7).unwrap_or(last), true)
    };
    format!("{} to {end}", first.get(..4).unwrap_or(first))
}

/// The line under a file account's name: its type, and when it closed.
pub fn account_kind(row: &Value) -> String {
    let mut words = if row["transfers_only"] == true {
        "Named only in transfers".to_string()
    } else if let Some(q) = row["quicken_type"].as_str() {
        q.to_string()
    } else {
        values::humanize(s(row, "type"))
    };
    if row["closed"] == true {
        words.push_str(&format!(
            " · closed {}",
            s(row, "closed_on").get(..4).unwrap_or("")
        ));
    }
    words
}

/// What an account left out means for its rows.
pub fn left_out_words(row: &Value) -> &'static str {
    if row["transfers_only"] == true {
        "Its transfers import as one-sided rows"
    } else if row["transactions"].as_u64().unwrap_or(0) == 0 {
        "No transactions in the file"
    } else {
        "Its rows are not imported; transfers into it import one-sided"
    }
}

/// The overlap warning ("Read this first"): its heading, what it means, and the one-press
/// cutoff's label.
pub fn overlap(o: &Value, name: &str) -> (String, String, String) {
    let months: Vec<&str> = arr(&o["months"])
        .iter()
        .filter_map(|m| m["month"].as_str())
        .collect();
    let held = o["held_rows"].as_u64().unwrap_or(0);
    let rows = o["rows"].as_u64().unwrap_or(0);
    (
        format!("Read this first: {name} may get some months twice"),
        format!(
            "It already holds {} rows in {} this file adds {} to ({}). That is usually an earlier import of the same history in another shape. If so, those months will count twice.",
            n(held),
            count(months.len() as u64, "month", "months"),
            n(rows),
            months.join(", ")
        ),
        format!(
            "Import only what is older than {}",
            values::date(s(o, "cutoff"))
        ),
    )
}

/// One account Quicken's year-end balances differ for, as the result's table shows it: where,
/// the file's balance, Purser's, the difference.
pub fn first_difference(r: &Value) -> Option<[String; 4]> {
    let b = arr(&r["balances"]).iter().find(|b| {
        b["difference"]
            .as_str()
            .is_some_and(|d| values::sign(d) != 0)
    })?;
    Some([
        values::date(s(b, "as_of")),
        values::money(b["file_balance"].as_str(), "USD"),
        values::money(b["ledger_balance"].as_str(), "USD"),
        values::money(b["difference"].as_str(), "USD"),
    ])
}

/// The "Checked against Quicken" sentence.
pub fn checked(matching: usize, differs: usize, left_open: usize) -> String {
    let mut out = format!(
        "{} {} Quicken's balance at every year end.",
        count(matching as u64, "account", "accounts"),
        if matching == 1 { "matches" } else { "match" }
    );
    if differs > 0 {
        out.push_str(&format!(
            " {} {}",
            n(differs as u64),
            if differs == 1 { "differs" } else { "differ" }
        ));
    }
    if left_open > 0 {
        out.push_str(&format!(
            "{} and {} {} open",
            if differs > 0 { "," } else { "" },
            n(left_open as u64),
            if left_open == 1 { "stays" } else { "stay" }
        ));
    }
    if differs > 0 || left_open > 0 {
        out.push(':');
    }
    out
}

/// Why an account closed in Quicken stays open.
pub fn left_open(o: &Value) -> String {
    if o["reason"] == "balance" {
        format!(
            "Left open: it holds {}",
            values::money(o["balance"].as_str(), "USD")
        )
    } else {
        format!(
            "Left open: {}",
            o["detail"].as_str().unwrap_or_else(|| s(o, "reason"))
        )
    }
}

/// The result's first line.
pub fn imported(result: &Value) -> String {
    let new = result["new_transactions"].as_u64().unwrap_or(0);
    let promoted = result["promoted"].as_u64().unwrap_or(0);
    if new == 0 && promoted > 0 {
        format!(
            "Posted {} already in Purser",
            count(promoted, "transaction", "transactions")
        )
    } else {
        format!(
            "Imported {}",
            count(new, "new transaction", "new transactions")
        )
    }
}

/// The steps for finding the Quicken for Mac data file.
pub const QUICKEN_STEPS: [&str; 3] = [
    "Quit Quicken. A file Quicken has open can be read half-written.",
    "In Files (or Finder on the Mac), open your .quicken file's package: on a Mac, right-click it and choose Show Package Contents; on Linux a .quicken package is an ordinary folder.",
    "Choose the file named data, or drop it on this window. It is usually tens of megabytes; nothing in it is changed.",
];
pub const QUICKEN_NOTE: &str = "Quicken for Mac has no QIF export, and its CSV export loses transfers and split lines; the data file has everything.";
pub const SAFE_AGAIN: &str =
    "Importing the same file again is always safe: rows already in Purser are skipped.";
pub const ADMIN_HOLDINGS: &str = "Only an admin can create accounts whose holdings are entered by hand. You can send one into an existing brokerage account whose holdings Purser tracks, leave it out, or ask an admin to run the import.";
pub const INVESTMENTS_HELP: &str = "A Quicken file's investment accounts bring what each held day by day, the file's prices and the accounts' cash. A security with no ticker needs one, or is priced by hand.";

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn each_refusal_has_the_webs_sentence() {
        let p = file_problem(
            &NetError::Status(
                409,
                r#"{"detail":{"code":"in_use","message":"locked"}}"#.into(),
            ),
            true,
        );
        assert_eq!(p.title, "Quicken still has this file open");
        assert_eq!(p.detail, "locked");
        let p = file_problem(
            &NetError::Status(422, r#"{"detail":{"code":"damaged"}}"#.into()),
            true,
        );
        assert!(p.advice.contains("File › Validate"));
        let p = file_problem(
            &NetError::Status(413, r#"{"detail":"the limit is 52428800 bytes"}"#.into()),
            true,
        );
        assert!(p.advice.starts_with("The limit is 50 MB. "));
        let p = file_problem(&NetError::Status(503, String::new()), false);
        assert_eq!(p.title, "Purser could not start reading the file");
        assert_eq!(
            commit_problem(&NetError::Unreachable("reset".into())).0,
            "The connection dropped"
        );
    }

    /// `net.rs` hands the pages the `detail` itself, not the answer around it.
    #[test]
    fn a_refusal_as_the_network_gives_it_reads_the_same() {
        let p = file_problem(
            &NetError::Status(409, r#"{"code":"in_use","message":"locked"}"#.into()),
            true,
        );
        assert_eq!(p.title, "Quicken still has this file open");
        let p = file_problem(
            &NetError::Status(413, "the limit is 52428800 bytes".into()),
            true,
        );
        assert!(p.advice.starts_with("The limit is 50 MB. "));
        let refused = NetError::Status(403, r#"{"code":"browser_sign_in_required"}"#.into());
        assert_eq!(file_problem(&refused, true).advice, notice::SIGN_IN_AGAIN);
        assert_eq!(commit_problem(&refused).1, notice::SIGN_IN_AGAIN);
    }

    #[test]
    fn an_overlap_offers_its_own_cutoff() {
        let (heading, body, button) = overlap(
            &json!({"cutoff":"2025-01-01","held_rows":120,"rows":118,"months":[{"month":"2024-11"},{"month":"2024-12"}]}),
            "Checking",
        );
        assert_eq!(
            heading,
            "Read this first: Checking may get some months twice"
        );
        assert!(body.starts_with(
            "It already holds 120 rows in 2 months this file adds 118 to (2024-11, 2024-12)."
        ));
        assert_eq!(button, "Import only what is older than Jan 1, 2025");
    }

    #[test]
    fn checked_against_quicken_names_what_differs() {
        assert_eq!(
            checked(3, 0, 0),
            "3 accounts match Quicken's balance at every year end."
        );
        assert_eq!(
            checked(1, 2, 1),
            "1 account matches Quicken's balance at every year end. 2 differ, and 1 stays open:"
        );
        let d = first_difference(&json!({"balances":[{"as_of":"2023-12-31","difference":"0.00"},{"as_of":"2024-12-31","file_balance":"10.00","ledger_balance":"7.50","difference":"2.50"}]})).unwrap();
        assert_eq!(d, ["Dec 31, 2024", "$10.00", "$7.50", "$2.50"]);
    }

    #[test]
    fn an_account_says_why_it_needs_you() {
        let row = json!({"name":"Old Card","transactions":12,"existing_account":{"review":true,"closed":true,"path":"liabilities.old_card"}});
        assert!(
            account_need(&row, &json!({}))
                .unwrap()
                .contains("is closed and takes no new rows")
        );
        let row = json!({"name":"__default__","transactions":3});
        assert_eq!(
            account_need(&row, &json!({"__default__":null})).unwrap(),
            "The file names no account. Choose where its rows go."
        );
        assert_eq!(account_group(false, "create"), Group::Create);
        assert_eq!(
            span(&json!({"first_date":"2014-03-02","last_date":"2026-12-20","closed":false})),
            "2014 to Dec 2026"
        );
    }
}
