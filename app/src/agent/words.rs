//! The integration's words, built from plain values so tests and every view say the same thing.
//! They are the web app's words (server #1266), so the apps stay in parity.

use super::api::{AgentInfo, AgentState, Mode, Summary};

/// "1 item", "3 items".
pub fn count(n: u32, one: &str) -> String {
    if n == 1 {
        format!("1 {one}")
    } else {
        format!("{n} {one}s")
    }
}

/// "1 day", "7 days".
pub fn days(n: u32) -> String {
    count(n, "day")
}

/// The agent's name as every button says it: the custom name from Settings, else "Agent".
pub fn agent_name(custom: &str) -> String {
    let t = custom.trim();
    if t.is_empty() {
        "Agent".into()
    } else {
        t.to_string()
    }
}

/// The status word beside the agent's name in the agent group.
pub fn status_word(s: &Summary) -> String {
    if s.claimed > 0 {
        "working".into()
    } else if s.answered_unseen > 0 {
        new_answers(s.answered_unseen)
    } else if s.agent.state == AgentState::Disconnected {
        "not connected".into()
    } else {
        "connected".into()
    }
}

pub fn new_answers(n: u32) -> String {
    format!("{} new answer{}", n, if n == 1 { "" } else { "s" })
}

/// The agent button's accessible name (and what the status line says): "Connect your AI agent"
/// before any agent was heard from, else "{name} {status}" (plus new answers while working).
pub fn agent_label(s: &Summary) -> String {
    if s.agent.state == AgentState::Never {
        return "Connect your AI agent".into();
    }
    let mut out = format!("{} {}", s.agent.name, status_word(s));
    if s.claimed > 0 && s.answered_unseen > 0 {
        out.push_str(&format!(", {}", new_answers(s.answered_unseen)));
    }
    out
}

/// The status line's agent part.
pub fn presence(s: Option<&Summary>) -> String {
    match s {
        None => "Agent: not loaded".into(),
        Some(s) if s.agent.state == AgentState::Never => "Agent: never connected".into(),
        Some(s) => agent_label(s),
    }
}

/// The hint on the disabled tools before any agent was heard from.
pub const QUICK_CONNECT: &str =
    "Give your agent a Purser token, then copy the instructions in Connect your AI agent.";

/// The disconnected card's body.
pub fn disconnected_card(agent: &AgentInfo, expire_days: u32, now: i64) -> (String, String) {
    let heading = format!("{} isn’t connected right now.", agent.name);
    let mut body = String::new();
    if let Some(last) = agent
        .last_heard_at
        .as_deref()
        .and_then(|t| super::time::relative(t, now))
    {
        body.push_str(&format!("Last heard from {last}"));
        if let Some(t) = &agent.token_name {
            body.push_str(&format!(", with the token {t}"));
        }
        body.push_str(". ");
    }
    body.push_str(
        "What you ask now waits in the queue and goes to your agent when it next connects. ",
    );
    body.push_str(&format!(
        "Unanswered items expire after {}.",
        days(expire_days)
    ));
    (heading, body)
}

/// The queue chip: "2 queued".
pub fn queue_chip(n: u32) -> String {
    format!("{n} queued")
}

/// The queue popover's heading and note.
pub fn queue_popover(n: u32, name: &str, expire_days: u32) -> (String, String) {
    (
        format!("{n} waiting for {name}"),
        format!(
            "Handed to it the next time it connects. Unanswered items expire after {}.",
            days(expire_days)
        ),
    )
}

/// The Ask popover's title.
pub fn popover_title(mode: Mode, name: &str) -> String {
    match mode {
        Mode::Question => format!("Ask {name}"),
        Mode::Change => format!("Have {name} change something"),
    }
}

/// The helper line under the message.
pub fn popover_helper(mode: Mode, name: &str) -> String {
    match mode {
        Mode::Change => format!(
            "{name} may change what its access allows. Each row lights up on this page as it changes."
        ),
        Mode::Question => {
            format!(
                "{name} is asked to answer only and change nothing. The answer opens in its panel."
            )
        }
    }
}

pub const NOT_CONNECTED_WARNING: &str = "Not connected. This waits in the queue.";

/// The Send button's words.
pub fn send_label(mode: Mode, name: &str) -> String {
    match mode {
        Mode::Change => format!("Send to {name}"),
        Mode::Question => "Ask".into(),
    }
}

/// The panel header's presence line.
pub fn panel_presence(agent: &AgentInfo, now: i64) -> String {
    match agent.state {
        AgentState::Connected => match &agent.token_name {
            Some(t) => format!("Connected · token “{t}”"),
            None => "Connected".into(),
        },
        _ => match agent
            .last_heard_at
            .as_deref()
            .and_then(|t| super::time::relative(t, now))
        {
            Some(l) => format!("Last heard from {l}"),
            None => "Not connected".into(),
        },
    }
}

/// An answer's footer: "{name} · 3 minutes ago · changed 2 rows".
pub fn answer_footer(name: &str, when: &str, changed: Option<u32>) -> String {
    let mut s = format!("{name} · {when}");
    match changed {
        Some(0) => s.push_str(" · made no changes"),
        Some(n) => s.push_str(&format!(" · changed {}", count(n, "row"))),
        None => {}
    }
    s
}

/// The Request done card's heading.
pub fn request_done(changed: u32) -> String {
    format!("Request done · {changed} changed")
}

/// The working strip: "Working on your request: …", "2 rows changed so far".
pub fn working(first_line: &str, changed: Option<u32>) -> (String, Option<String>) {
    (
        format!("Working on your request: {first_line}"),
        changed.map(|n| format!("{} changed so far", count(n, "row"))),
    )
}

/// The connect steps' instructions for the agent, with the agent socket's address.
pub fn connect_instructions(public_url: &str) -> (String, String) {
    let socket = match url::Url::parse(public_url).and_then(|u| u.join("/agent-ui/socket")) {
        Ok(mut u) => {
            let scheme = if u.scheme() == "https" { "wss" } else { "ws" };
            let _ = u.set_scheme(scheme);
            u.to_string()
        }
        Err(_) => "/agent-ui/socket".into(),
    };
    let instructions = format!(
        "Connect to the Purser UI at {socket} with your Purser token, or check for agent requests \
         with the list_agent_requests tool. Answer each question or change request that arrives, \
         reading and changing data only through Purser’s MCP tools. Follow the purser-ui skill."
    );
    (socket, instructions)
}

pub const ASK_ADMIN_FOR_TOKEN: &str = "Ask a Purser admin to create a token for your agent.";

/// An audit field name as people read it: `account_id` → "Account id".
pub fn field_name(field: &str) -> String {
    let name = field.replace('_', " ");
    let mut c = name.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => name,
    }
}

/// Whether `s` is a day as the server writes one (`2026-12-24`).
fn is_day(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 10
        && b[4] == b'-'
        && b[7] == b'-'
        && b.iter()
            .enumerate()
            .all(|(i, c)| i == 4 || i == 7 || c.is_ascii_digit())
}

/// Whether `s` is an amount as the server writes one (`-11.99`, `2400.0000`): a decimal with
/// its cents, so a year or a count is never read as money.
fn is_amount(s: &str) -> bool {
    let digits = s.strip_prefix('-').unwrap_or(s);
    match digits.split_once('.') {
        Some((int, frac)) => {
            !int.is_empty()
                && frac.len() >= 2
                && int.bytes().all(|c| c.is_ascii_digit())
                && frac.bytes().all(|c| c.is_ascii_digit())
        }
        None => false,
    }
}

/// An anchor's or a reference's label with its values written as the app writes them
/// (§17.4 "Values"): "Spotify · -11.99 · 2026-12-24" reads "Spotify · -$11.99 · Dec 24,
/// 2026", "EXCO lot of 2025-03-01" reads "EXCO lot of Mar 1, 2025". Other words stay.
pub fn label_words(label: &str) -> String {
    use crate::kit::values;
    label
        .split(" · ")
        .map(|part| {
            if is_day(part) {
                values::date(part)
            } else if is_amount(part) {
                values::money(Some(part), "USD")
            } else if let Some((symbol, day)) = part.split_once(" lot of ")
                && is_day(day)
            {
                format!("{symbol} lot of {}", values::date(day))
            } else {
                part.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join(" · ")
}

/// A transaction reference told apart from the others of the same payee (R2): "Spotify ·
/// -$11.99 · Dec 24, 2026", from the row's own read (`TransactionOut`).
pub fn transaction_words(payee: &str, v: &serde_json::Value) -> Option<String> {
    use crate::kit::values;
    let amount = v.get("amount")?.as_str()?;
    let date = v.get("date")?.as_str()?;
    let currency = v.get("currency").and_then(|c| c.as_str()).unwrap_or("USD");
    // The row's own payee (or bank text) where it has one; else the reference's words.
    let payee = ["payee", "description"]
        .iter()
        .find_map(|k| v.get(*k).and_then(|p| p.as_str()).filter(|p| !p.is_empty()))
        .unwrap_or(payee);
    Some(format!(
        "{payee} · {} · {}",
        values::money(Some(amount), currency),
        values::date(date)
    ))
}

/// An audit value of `field` as text: a day in words, an amount as money (§17.4), else
/// [`value_words`].
pub fn field_value_words(field: &str, v: Option<&serde_json::Value>) -> String {
    use crate::kit::values;
    match v.and_then(|v| v.as_str()) {
        Some(s) if is_day(s) => values::date(s),
        Some(s) if is_amount(s) && (field.contains("amount") || field.contains("balance")) => {
            values::money(Some(s), "USD")
        }
        _ => value_words(v),
    }
}

/// An audit value as text: "—" for nothing, "Yes"/"No", lists and objects flattened.
pub fn value_words(v: Option<&serde_json::Value>) -> String {
    use serde_json::Value;
    match v {
        None | Some(Value::Null) => "—".into(),
        Some(Value::String(s)) if s.is_empty() => "—".into(),
        Some(Value::String(s)) => s.clone(),
        Some(Value::Bool(b)) => if *b { "Yes" } else { "No" }.into(),
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::Array(a)) if a.is_empty() => "None".into(),
        Some(Value::Array(a)) => a
            .iter()
            .map(|x| value_words(Some(x)))
            .collect::<Vec<_>>()
            .join(", "),
        Some(Value::Object(o)) => o
            .iter()
            .map(|(k, x)| format!("{} {}", field_name(k), value_words(Some(x))))
            .collect::<Vec<_>>()
            .join("; "),
    }
}

/// The undo hint for a record's undo tool.
pub fn undo_hint(tool: &str) -> String {
    let known = match tool {
        "update_transaction" => "edit the transaction back to its previous values.",
        "void_transaction" => "void or restore the transaction from its row.",
        "unsplit_transaction" => "open the split and unsplit the transaction.",
        "reverse_value_change" => "reverse the value change from its row.",
        "reverse_position_event" => "reverse the position event from the holding.",
        "save_budget" => "restore the previous targets from the budget.",
        other => return format!("To undo, use {other}."),
    };
    format!("To undo, {known}")
}

/// The first line of a message (the working strip quotes it).
pub fn first_line(text: &str) -> &str {
    text.lines().next().unwrap_or("")
}

#[cfg(test)]
mod value_tests {
    use super::*;

    #[test]
    fn labels_write_their_values_as_the_app_does() {
        assert_eq!(
            label_words("Spotify · -11.99 · 2026-12-24"),
            "Spotify · -$11.99 · Dec 24, 2026"
        );
        assert_eq!(
            label_words("Transaction · Spotify · −$11.99 · Dec 24, 2026"),
            "Transaction · Spotify · −$11.99 · Dec 24, 2026"
        );
        assert_eq!(
            label_words("EXCO lot of 2025-03-01"),
            "EXCO lot of Mar 1, 2025"
        );
        assert_eq!(
            label_words("Budget line · Groceries · 2026"),
            "Budget line · Groceries · 2026"
        );
        let tx = serde_json::json!({"amount": "-11.9900", "date": "2026-11-24"});
        assert_eq!(
            transaction_words("Spotify", &tx).as_deref(),
            Some("Spotify · -$11.99 · Nov 24, 2026")
        );
        let v = serde_json::json!("2026-12-01");
        assert_eq!(field_value_words("date", Some(&v)), "Dec 1, 2026");
        let v = serde_json::json!("-42.1000");
        assert_eq!(field_value_words("amount", Some(&v)), "-$42.10");
        assert_eq!(field_value_words("quantity", Some(&v)), "-42.1000");
    }
}
