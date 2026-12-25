//! Mapping a discovered bank account (finding G3): the form starts from the server's proposal
//! for it (name, type, path, starting balance; decision 126) and says what the proposal rests
//! on, as the web's `pages/wizard/MapFeedAccountForm.tsx` does. Without a proposal it falls back
//! to the bank's name alone.

use serde_json::{Value, json};

/// The real account types a feed account can become, in the web's order and words.
pub const TYPES: [(&str, &str); 7] = [
    ("checking", "Checking"),
    ("savings", "Savings"),
    ("credit_card", "Credit card"),
    ("cash", "Cash"),
    ("brokerage", "Brokerage"),
    ("loan", "Loan"),
    ("property", "Asset (house, car, …)"),
];

/// The types whose balance is the sum of their transactions: only they can start from the
/// bank's balance (decision 123).
pub const STARTING_BALANCE_TYPES: [&str; 4] = ["checking", "savings", "credit_card", "cash"];

/// What the form starts from.
#[derive(Debug, PartialEq)]
pub struct Start {
    pub name: String,
    pub kind: String,
    pub path: String,
    pub starting_balance: bool,
}

fn s(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}

/// The bank's name for the account, or its external id.
pub fn bank_name(row: &Value) -> &str {
    match s(&row["name"]) {
        "" => s(&row["external_id"]),
        name => name,
    }
}

/// The form's first values: the proposal's, else a guess from the bank's name.
pub fn start(row: &Value) -> Start {
    let name = bank_name(row);
    let external = s(&row["external_id"]);
    let proposal = &row["proposal"];
    if proposal.is_object() {
        let kind = s(&proposal["type"]);
        let kind = if kind.is_empty() {
            guess_type(name)
        } else {
            kind
        };
        return Start {
            name: match s(&proposal["name"]) {
                "" => name.to_string(),
                n => n.to_string(),
            },
            kind: kind.to_string(),
            path: match s(&proposal["path"]) {
                "" => default_path(kind, name, external),
                p => p.to_string(),
            },
            starting_balance: proposal["starting_balance"].as_bool().unwrap_or(true),
        };
    }
    let kind = guess_type(name);
    Start {
        name: name.to_string(),
        kind: kind.to_string(),
        path: default_path(kind, name, external),
        starting_balance: true,
    }
}

/// The lines the web shows with the form, in its words: why this type is proposed, the
/// duplicate warning, what starting from the bank's balance does, and what mapping imports.
pub fn notes(row: &Value) -> Vec<String> {
    let proposal = &row["proposal"];
    let mut notes = Vec::new();
    if proposal.is_object() {
        let basis = if !proposal["note"].is_null() && !s(&proposal["note"]).is_empty() {
            Some(
                "The bank also lists investments in this account. If it is an investment account, choose Brokerage.",
            )
        } else {
            match s(&proposal["type_basis"]) {
                "holdings" => Some("Proposed because the bank lists holdings for this account."),
                "name" => Some("Proposed from the bank's name for this account."),
                "balance" => Some(
                    "Proposed because the account owes money; the bank's name does not say what it is.",
                ),
                "default" => Some(
                    "The bank's data does not say what kind of account this is. Please check the type.",
                ),
                _ => None,
            }
        };
        notes.extend(basis.map(str::to_string));
    }
    notes.push("After mapping, the type can change only among checking, savings and cash.".into());
    if s(&proposal["action"]) == "ignore" {
        let of = s(&proposal["duplicate_of"]);
        let named = if !of.is_empty() && !of.starts_with("fa_") {
            format!(" ({of})")
        } else {
            String::new()
        };
        notes.push(format!(
            "This looks like an account another bank login already delivers{named}. If it is the same account, ignore it instead of mapping it."
        ));
    }
    notes.push(
        "Start from the bank's balance: the bank sends about three months of transactions and no balance from before them. Purser adds one starting entry so the account matches the balance the bank reports, and lowers that entry by itself if you import older history later. Only checking, savings, credit card and cash accounts can start from it."
            .into(),
    );
    notes.push(
        "Transactions already fetched for this bank account import as soon as it is mapped.".into(),
    );
    notes
}

/// The open real accounts in the feed's currency that the bank account can be mapped onto, as
/// (id, the choice's words), and what the request needs of each: its type and the day Purser
/// proposes importing from (`proposed_feed_start`, decision 207).
pub fn targets(accounts: &[Value], currency: &str) -> (Vec<(String, String)>, Value) {
    let mut choices = Vec::new();
    let mut facts = json!({});
    for a in accounts {
        if !a["closed_at"].is_null() || a["is_virtual"] == true || s(&a["currency"]) != currency {
            continue;
        }
        let id = s(&a["id"]).to_string();
        // The account by its name (DESIGN.md §17.4: a ledger path only where the person edits it).
        let mut words = s(&a["name"]).to_string();
        if !a["external_id"].is_null() && !s(&a["external_id"]).is_empty() {
            words.push_str(" (replaces its current feed)");
        }
        let proposed = s(&a["proposed_feed_start"]);
        if let Some(day) = crate::data::date_words(proposed, true) {
            words.push_str(&format!(" · imports from {day}"));
        }
        facts[&id] = json!({"type": a["type"], "proposed_feed_start": a["proposed_feed_start"]});
        choices.push((id, words));
    }
    (choices, facts)
}

/// The `POST /connections/{id}/map` body from the form's values. `facts` is `targets`'s.
/// Starting from the bank's balance is sent only for a type that can (decision 123); an
/// existing account with no day typed imports from the day Purser proposes, as the web fills in.
pub fn request(v: &Value, external: &str, currency: &str, facts: &Value) -> Result<Value, String> {
    let create = v["target"] == "create";
    let kind = if create {
        s(&v["type"])
    } else {
        s(&facts[s(&v["target"])]["type"])
    };
    let starting = v["starting_balance"] == "true" && STARTING_BALANCE_TYPES.contains(&kind);
    let mut result = json!({"external_id": external, "starting_balance": starting});
    if create {
        if s(&v["name"]).is_empty() || s(&v["path"]).is_empty() {
            return Err("Enter a name and a ledger path.".into());
        }
        result["create"] =
            json!({"name": v["name"], "path": v["path"], "type": v["type"], "currency": currency});
    } else {
        result["account_id"] = v["target"].clone();
    }
    let typed = s(&v["feed_start"]);
    let proposed = if create {
        ""
    } else {
        s(&facts[s(&v["target"])]["proposed_feed_start"])
    };
    let day = if typed.is_empty() { proposed } else { typed };
    if !day.is_empty() {
        if !crate::register::views::valid_day(day) {
            return Err("Use YYYY-MM-DD for the start date.".into());
        }
        result["feed_start"] = json!(day);
    }
    Ok(result)
}

/// The type a bank account's name suggests (the web's `guessAccountType`): the words a bank
/// uses for the product win over a brand name; anything unrecognised is checking.
pub fn guess_type(name: &str) -> &'static str {
    let lower = name.to_lowercase().replace("401(k)", "401k");
    let words: Vec<&str> = lower
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .filter(|w| !w.is_empty())
        .collect();
    let spaced = format!(" {} ", words.join(" "));
    let has = |phrases: &[&str]| phrases.iter().any(|p| spaced.contains(&format!(" {p} ")));
    let starts = |stems: &[&str]| words.iter().any(|w| stems.iter().any(|s| w.starts_with(s)));
    if has(&["checking", "chequing"]) {
        "checking"
    } else if has(&["saving", "savings", "money market"]) {
        "savings"
    } else if has(&["mortgage", "loan", "heloc", "line of credit"]) {
        "loan"
    } else if starts(&[
        "brokerage",
        "investment",
        "investing",
        "ira",
        "roth",
        "401k",
        "403b",
        "retirement",
        "securities",
    ]) {
        "brokerage"
    } else if has(&[
        "credit",
        "card",
        "visa",
        "mastercard",
        "amex",
        "american express",
    ]) {
        "credit_card"
    } else {
        "checking"
    }
}

/// The ledger label for a bank account: its name lower-cased, other characters as `_`.
fn label(name: &str, external: &str) -> String {
    let source = if name.is_empty() { external } else { name };
    let mut out = String::new();
    for c in source.to_lowercase().chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' {
            out.push(c);
        } else if !out.ends_with('_') {
            out.push('_');
        }
    }
    out.trim_matches('_').to_string()
}

/// The path a new account gets: cards and loans under `liabilities.`, the rest under `assets.`.
pub fn default_path(kind: &str, name: &str, external: &str) -> String {
    let root = if matches!(kind, "credit_card" | "loan") {
        "liabilities"
    } else {
        "assets"
    };
    format!("{root}.{}", label(name, external))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_form_starts_from_the_servers_proposal() {
        let row = json!({"external_id": "ext-1", "name": "Rewards Card", "currency": "USD",
            "proposal": {"action": "map", "name": "Rewards Card", "type": "credit_card",
                "path": "liabilities.rewards_card", "starting_balance": true,
                "type_basis": "balance", "confident": true}});
        assert_eq!(
            start(&row),
            Start {
                name: "Rewards Card".into(),
                kind: "credit_card".into(),
                path: "liabilities.rewards_card".into(),
                starting_balance: true,
            }
        );
        assert!(notes(&row)[0].starts_with("Proposed because the account owes money"));
    }

    #[test]
    fn without_a_proposal_the_bank_name_decides() {
        let row = json!({"external_id": "ext-2", "name": "Discover Online Savings"});
        let start = start(&row);
        assert_eq!(start.kind, "savings");
        assert_eq!(start.path, "assets.discover_online_savings");
        assert_eq!(guess_type("Example Auto Loan"), "loan");
        assert_eq!(guess_type("Example 401(k)"), "brokerage");
        assert_eq!(guess_type("Example Visa"), "credit_card");
        assert_eq!(guess_type("Example Everyday"), "checking");
        assert_eq!(
            default_path("credit_card", "", "Card-9"),
            "liabilities.card_9"
        );
    }

    #[test]
    fn a_likely_duplicate_says_so() {
        let row = json!({"external_id": "ext-3", "name": "Checking",
            "proposal": {"action": "ignore", "duplicate_of": "Everyday Checking", "name": "Checking",
                "type": "checking", "path": "assets.checking", "starting_balance": true,
                "type_basis": "name", "confident": true}});
        assert!(notes(&row).iter().any(|n| n
            == "This looks like an account another bank login already delivers (Everyday Checking). If it is the same account, ignore it instead of mapping it."));
        let internal = json!({"proposal": {"action": "ignore", "duplicate_of": "fa_123"}});
        assert!(notes(&internal).iter().any(|n| {
            n.starts_with("This looks like an account another bank login already delivers. If")
        }));
    }

    #[test]
    fn an_existing_account_imports_from_the_proposed_day_and_starts_only_where_it_can() {
        let accounts = [
            json!({"id": "a1", "name": "Everyday", "path": "assets.everyday", "type": "checking",
                "currency": "USD", "proposed_feed_start": "2026-12-12"}),
            json!({"id": "a2", "name": "House", "path": "assets.house", "type": "property",
                "currency": "USD"}),
            json!({"id": "a3", "name": "Euro", "path": "assets.euro", "type": "checking",
                "currency": "EUR"}),
        ];
        let (choices, facts) = targets(&accounts, "USD");
        assert_eq!(
            choices,
            [
                (
                    "a1".to_string(),
                    "Everyday · imports from Dec 12, 2026".to_string()
                ),
                ("a2".to_string(), "House".to_string()),
            ]
        );
        let body = request(
            &json!({"target": "a1", "starting_balance": "true", "feed_start": ""}),
            "ext",
            "USD",
            &facts,
        )
        .unwrap();
        assert_eq!(
            body,
            json!({"external_id": "ext", "account_id": "a1", "starting_balance": true,
                "feed_start": "2026-12-12"})
        );
        let body = request(
            &json!({"target": "a2", "starting_balance": "true", "feed_start": ""}),
            "ext",
            "USD",
            &facts,
        )
        .unwrap();
        assert_eq!(body["starting_balance"], false);
        let body = request(
            &json!({"target": "create", "name": "Card", "path": "liabilities.card",
                "type": "credit_card", "starting_balance": "true", "feed_start": ""}),
            "ext",
            "USD",
            &facts,
        )
        .unwrap();
        assert_eq!(
            body,
            json!({"external_id": "ext", "starting_balance": true, "create": {"name": "Card",
                "path": "liabilities.card", "type": "credit_card", "currency": "USD"}})
        );
    }
}
