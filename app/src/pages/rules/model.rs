//! Human-readable clauses, keeping the stored text available for audit.
use super::{money, txt};
use serde_json::{Value, json};

pub fn sentence(rule: &Value, name: impl Fn(&str) -> String) -> String {
    if let Some(s) = rule["sentence"].as_str() {
        return s.into();
    }
    let predicate = txt(rule, "predicate");
    let mut quoted = false;
    let mut begin = 0;
    let mut parts = Vec::new();
    for (pos, ch) in predicate.char_indices() {
        if ch == '"' {
            quoted = !quoted;
        }
        if !quoted && predicate[pos..].starts_with(" AND ") {
            parts.push(&predicate[begin..pos]);
            begin = pos + 5;
        }
    }
    parts.push(&predicate[begin..]);
    let terms = parts
        .iter()
        .map(|&p| match p {
            "every row" => "every transaction".into(),
            "debit" => "money out".into(),
            "credit" => "money in".into(),
            p if p.starts_with("account in ") => format!(
                "on {}",
                p[11..]
                    .split(", ")
                    .map(&name)
                    .collect::<Vec<_>>()
                    .join(" or ")
            ),
            p if p.starts_with("amount ") => {
                let mut fields = p.split_whitespace();
                fields.next();
                let verb = match fields.next() {
                    Some("=") => "is",
                    Some(">=") => "is at least",
                    Some("<=") => "is at most",
                    _ => return p.into(),
                };
                format!("amount {verb} {}", money(&json!(fields.next())))
            }
            p => {
                if let Some((field, text)) = p.split_once('"') {
                    let field = field
                        .replace("payee_or_description", "payee or bank text")
                        .replace("description", "bank text")
                        .replace("equals", "is")
                        .replace("prefix", "starts with");
                    format!("{field}\"{text}")
                } else {
                    p.to_string()
                }
            }
        })
        .collect::<Vec<String>>()
        .join(", ");
    let action = txt(rule, "action");
    let result = if let Some(payee) = action.strip_prefix("-> payee ") {
        format!("rename the payee to {payee}")
    } else if let Some(target) = action
        .strip_prefix("-> [")
        .and_then(|x| x.strip_suffix(']'))
    {
        format!("transfer to {}", name(target))
    } else if action == "-> a deleted category" {
        // A deleted rule whose category was deleted since (purser#1609).
        "a deleted category".into()
    } else if let Some(category) = action.strip_prefix("-> ") {
        format!("category {}", name(category))
    } else {
        action.into()
    };
    format!("{terms} → {result}")
}

/// The server rejects confirmation if the count changes between the two requests.
/// What saving a transfer rule asks before it links `count` pairs now, in the web's words
/// (`Rules.tsx`): activating it (`/rules/{id}/state`) or changing it. `None` when it links
/// none: then it is saved without asking (G11).
pub fn link_question(path: &str, count: u64) -> Option<String> {
    if count == 0 {
        return None;
    }
    let pairs = |more: &str| {
        if count == 1 {
            format!("1 {more}pair")
        } else {
            format!("{count} {more}pairs")
        }
    };
    Some(if path.ends_with("/state") {
        format!(
            "Activating this rule links {} now, as soon as you confirm (also any your matching option would leave as cards). Linking transactions changes no balance, so the balance check cannot catch a wrong one; unlink one from the rule's list.",
            pairs("")
        )
    } else {
        format!(
            "This change links {} now, as soon as you confirm (also any your matching option would leave as cards).",
            pairs("more ")
        )
    })
}

pub fn confirm_count(message: &str) -> Option<u64> {
    let count = message
        .split_once("would link ")?
        .1
        .split_whitespace()
        .next()?
        .parse()
        .ok()?;
    let expected = message
        .split_once("confirm_links=")?
        .1
        .split_whitespace()
        .next()?
        .parse::<u64>()
        .ok()?;
    (count == expected).then_some(count)
}
pub fn state_name(state: &str) -> &str {
    match state {
        "active" => "Active",
        "disabled" => "Paused",
        "archived" => "Deleted",
        "draft" => "Draft",
        s => s,
    }
}
pub fn kind(section: &str) -> &'static str {
    match section {
        "rules/rename" => "rename",
        "rules/transfers" => "transfer_link",
        _ => "categorize",
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_rule_that_links_nothing_does_not_ask() {
        assert_eq!(link_question("/rules/r1/state", 0), None);
        assert_eq!(
            link_question("/rules/r1/state", 1).unwrap(),
            "Activating this rule links 1 pair now, as soon as you confirm (also any your matching option would leave as cards). Linking transactions changes no balance, so the balance check cannot catch a wrong one; unlink one from the rule's list."
        );
        assert!(
            link_question("/rules/r1", 3)
                .unwrap()
                .starts_with("This change links 3 more pairs now")
        );
    }
    #[test]
    fn payee_text_and_unknown_clauses_survive() {
        let rule = json!({"predicate":"description contains \"A AND B\" AND debit AND new clause","action":"-> expenses.food"});
        assert_eq!(
            sentence(&rule, |_| "Food".into()),
            "bank text contains \"A AND B\", money out, new clause → category Food"
        );
        let rule = json!({"predicate": "payee contains \"Example Hobby\"", "action": "-> a deleted category"});
        assert_eq!(
            sentence(&rule, |path| path.to_uppercase()),
            "payee contains \"Example Hobby\" → a deleted category"
        );
    }
    #[test]
    fn link_confirmation_requires_the_servers_exact_count() {
        assert_eq!(
            confirm_count("would link 12 historical pairs. Pass confirm_links=12 to proceed"),
            Some(12)
        );
        assert_eq!(
            confirm_count("would link 9 pairs. Pass confirm_links=12 to proceed"),
            None
        );
        assert_eq!(confirm_count("Unauthorized"), None);
    }
}
