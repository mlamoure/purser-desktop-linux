//! Settings payloads. Secret fields are write-only. Blank preserves a value on an
//! edit, explicit removal sends null, and changed origins require fresh credentials.
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use url::Url;

pub type Fields = BTreeMap<&'static str, String>;
pub type Flags = BTreeSet<&'static str>;
pub fn list(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}
pub fn text<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap_or_default()
}
pub fn words(v: &Value) -> String {
    list(v)
        .iter()
        .filter_map(Value::as_str)
        .collect::<Vec<_>>()
        .join(", ")
}
pub fn path_id(v: &Value) -> String {
    url::form_urlencoded::byte_serialize(text(v, "id").as_bytes()).collect()
}
fn receiver(address: &str) -> Result<Url, String> {
    let url = Url::parse(address.trim()).map_err(|_| "Enter a valid receiver URL.")?;
    if !matches!(url.scheme(), "https" | "http")
        || url.host().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err("Enter an HTTP or HTTPS URL without embedded credentials.".into());
    }
    Ok(url)
}
pub fn origins(input: &str) -> Result<Value, String> {
    let mut values = Vec::new();
    for addr in input
        .split(|c: char| c.is_whitespace() || c == ',')
        .filter(|x| !x.is_empty())
    {
        let u = receiver(addr)?;
        if u.scheme() != "https" || u.query().is_some() || u.fragment().is_some() || u.path() != "/"
        {
            return Err("Each origin needs an HTTPS host and optional port, without a path, query or fragment.".into());
        }
        let origin = u.origin().ascii_serialization();
        if !values.contains(&origin) {
            values.push(origin)
        }
    }
    Ok(json!({"event_callback_origins":values}))
}
pub fn integration(values: &Fields, enabled: bool, original: &Value) -> Result<Value, String> {
    let name = values["name"].trim();
    let icon = values["icon"].trim();
    let days = values["days"]
        .trim()
        .parse::<u32>()
        .ok()
        .filter(|n| (1..=90).contains(n))
        .ok_or("Expiry must be between 1 and 90 days.")?;
    if name.chars().count() > 40 {
        return Err("Use up to 40 characters for the name.".into());
    }
    if icon.len() > 64
        || !icon
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_')
    {
        return Err(
            "Use a Material Symbols name of at most 64 lowercase letters, digits and underscores."
                .into(),
        );
    }
    let mut changes = json!({"agent_ui_enabled":enabled,"agent_ui_name":name,"agent_ui_icon":(!icon.is_empty()).then_some(icon),"agent_ui_expire_days":days});
    if let Some(fields) = changes.as_object_mut() {
        fields.retain(|key, value| original[key] != *value)
    }
    if changes == json!({}) {
        return Err("No changes to save.".into());
    }
    Ok(changes)
}
pub fn hook(
    original: &Value,
    openclaw: bool,
    fields: &Fields,
    flags: &Flags,
    events: &BTreeSet<String>,
) -> Result<Value, String> {
    let raw = |key: &str| fields.get(key).map_or("", String::as_str);
    let get = |key: &str| raw(key).trim();
    let editing = original["id"].is_string();
    let url = receiver(get("url"))?;
    if !list(&original["unreadable"]).is_empty() && !flags.contains("replaced") {
        return Err("Re-enter the unreadable settings and confirm their replacement.".into());
    }
    if editing && receiver(text(original, "url")).map(|u| u.origin()).ok() != Some(url.origin()) {
        if openclaw && raw("token").is_empty() {
            return Err("Re-enter the hook token for the new receiver.".into());
        }
        if !openclaw
            && original["has_auth_header"] == true
            && raw("header").is_empty()
            && !flags.contains("remove_header")
        {
            return Err("Replace or remove the authentication header for the new receiver.".into());
        }
    }
    let types = if !openclaw && flags.contains("all") {
        json!(["*"])
    } else {
        if events.is_empty() || events.contains("*") {
            return Err("Select at least one event type.".into());
        }
        json!(events)
    };
    let mut filters = json!({});
    for k in [
        "account",
        "category",
        "min_amount",
        "max_amount",
        "direction",
    ] {
        if !get(k).is_empty() {
            filters[k] = json!(get(k))
        }
    }
    let terms = get("text")
        .split([',', '\n'])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>();
    if !terms.is_empty() {
        filters["text"] = json!(terms)
    }
    if filters == json!({}) {
        filters = Value::Null
    }
    let mut body = json!({"url":get("url"),"event_types":types,"include_corrections":flags.contains("corrections"),"filters":filters});
    if !editing {
        body["kind"] = json!(if openclaw { "openclaw" } else { "generic" })
    }
    if openclaw {
        let mut o = json!({});
        if !editing && raw("token").is_empty() {
            return Err("Enter the hook token.".into());
        }
        if !raw("token").is_empty() {
            o["token"] = json!(raw("token"))
        }
        for k in ["agent_id", "channel", "to", "instruction"] {
            o[k] = json!((!get(k).is_empty()).then_some(get(k)))
        }
        body["openclaw"] = o;
    } else {
        if flags.contains("remove_secret") {
            body["secret"] = Value::Null
        } else if !raw("secret").is_empty() {
            body["secret"] = json!(raw("secret"))
        }
        let name = if get("header_name").is_empty() {
            "Authorization"
        } else {
            get("header_name")
        };
        if flags.contains("remove_header") {
            body["auth_header"] = Value::Null
        } else if !raw("header").is_empty() {
            body["auth_header"] = json!({"name":name,"value":raw("header")})
        } else if original["has_auth_header"] == true && name != text(original, "auth_header_name")
        {
            body["auth_header"] = json!({"name":name})
        }
    }
    Ok(body)
}
// ---- words (the web's `Events.tsx`, `EventSubscriptions.tsx`, `AdminWebhooks.tsx`, `AskBefore.tsx`)

pub const INTRO: &str = "An event is something that happens in your ledger: a bill that is late, a budget line that goes over, a bank login that needs you. Purser can send events out in two ways:";
pub const INTRO_SUBS: &str = "Event subscriptions are set up by an agent, through its token, when you ask it to watch for something. You only allow the address it sends to.";
pub const INTRO_HOOKS: &str =
    "Webhooks are set up by you, on this page. You choose the events and the address.";
pub const INTRO_POLL: &str = "An agent can also ask Purser what has happened since it last asked. That needs nothing set up and is not listed here. An event can carry amounts, dates and accounts, so have events sent only to an address you trust.";
pub const SUBS_HELP: &str = "Purser sends an agent's events only to an address you have allowed. When your agent asks for a new one, it appears under Waiting for you, to allow from its menu. A subscription belongs to the token that made it: it ends when that token is revoked, and lapses unless the agent renews it.";
pub const WAITING_HELP: &str = "An agent asked Purser to send events to an address that is not allowed yet. Allow it only if you recognise the address as your agent platform's. Nothing is sent there until you do, and the agent then subscribes again.";
pub const ORIGINS_HELP: &str = "Your agent platform's receiver, not Purser's own address. Allowing a request adds it here, or type each one: an exact https origin (scheme, host and port) on its own line. The receiver may be on your home network.";
pub const HOOKS_HELP: &str = "You choose the events, any filters, and the address to post them to: a program you run, or your OpenClaw gateway, which hands each event to an agent. A webhook's body also carries the payee and the bank's description.";
pub const HTTP_WARNING: &str = "A token or header value sent to an http:// address can be read by anyone on the way. Purser takes an http address with one only when it is written as a private IP, localhost, a single-label name, or a name under .local, .internal or .home.arpa; it does not check where the name resolves, so use https unless you know it stays on your network.";
pub const FILTERS_HELP: &str = "Every filter you set must hold. An event that does not carry what a filter looks at is not sent: with an amount filter, only events that have an amount are sent.";
pub const DIRECTION_HELP: &str = "On the account above when one is set: a transfer into checking is money in for checking. A transfer between your own accounts is neither in nor out otherwise.";
pub const CORRECTIONS: &str = "Also send every correction (each reversal and replacement written when a posted row is edited, split, voided or restored, even for rows this webhook was already told about)";
pub const CORRECTIONS_HELP: &str = "Without it, a webhook announces a row once, when it first matches, if the row was first posted after the webhook was added and within the last 7 days. So a bank transaction categorized a day later is sent then, marked as a correction; an edit of a row already sent, or old history categorized today, is not.";
pub const ASK_1: &str = "A confirmation step for four changes an agent can make: closing a hand-valued asset, posting a reconciliation adjustment, setting or removing a starting balance, and replacing the active budget. When it is on, Purser pauses the change and your agent's app shows you the figure and asks yes or no; saying no writes nothing. It also asks which account you meant when a name matches more than one.";
pub const ASK_2: &str = "It is off unless you turn it on, and most households leave it off: every change an agent makes is in the audit log and can be reversed.";
pub const ASK_3: &str = "Purser cannot show you a question itself: the agent's app has to. The MCP feature for this is called elicitation, and the setting does something only when both of these are true of the app your agent runs in:";
pub const ASK_3A: &str =
    "• it supports elicitation (look for \"MCP elicitation\" in the app's documentation), and";
pub const ASK_4: &str = "• it connects with MCP version 2026-07-28 or later. An older app cannot be asked even if it supports elicitation, because the question travels in the reply to the agent's call.";
pub const ASK_5: &str = "Many apps do neither yet, and an agent that runs with nobody at the keyboard (a scheduled job, a background runtime) has no one to ask. For such an app, \"Ask when the agent's app can\" changes nothing: the agent goes ahead. \"Always ask\" refuses those four changes from it, with a message that says where you can make the change yourself.";
pub const ASK_AUDIT: &str = "To see which happened, open the call in the audit log: it records whether the question went out, what the app answered, or that the app could not ask.";
pub const ASK_6: &str = "It is a courtesy, not a lock: the answer is whatever the app reports, and Purser cannot see who gave it. To limit what an agent can do, give it a read-only token.";

/// A row as one line of words, for its accessible name and Ctrl+C: its cells, separated by tabs.
pub fn row_text(id: super::ListId, v: &Value) -> String {
    let cells: Vec<String> = match id {
        super::ListId::Requests => vec![
            text(v, "token_name").into(),
            text(v, "origin").into(),
            if v["status"] == "pending" {
                "Waiting for you"
            } else {
                "Dismissed"
            }
            .into(),
        ],
        super::ListId::Subs => vec![
            text(v, "event").into(),
            text(v, "token_name").into(),
            text(v, "origin").into(),
        ],
        super::ListId::Hooks => vec![
            text(v, "url").into(),
            if v["kind"] == "openclaw" {
                "OpenClaw"
            } else {
                "Webhook"
            }
            .into(),
            if v["active"] == true { "On" } else { "Off" }.into(),
            hook_events(v),
        ],
    };
    cells
        .into_iter()
        .map(|c| c.replace(['\t', '\n'], " "))
        .collect::<Vec<_>>()
        .join("\t")
}

/// What a row's menu is called after ("More actions for …").
pub fn row_name(id: super::ListId, v: &Value) -> String {
    match id {
        super::ListId::Requests => text(v, "origin").into(),
        super::ListId::Subs => format!("{}, {}", text(v, "token_name"), text(v, "event")),
        super::ListId::Hooks => text(v, "url").into(),
    }
}

/// A receiver's origin, for a test's result.
pub fn destination(v: &Value) -> String {
    Url::parse(text(v, "url"))
        .map(|u| u.origin().ascii_serialization())
        .unwrap_or_else(|_| text(v, "url").into())
}

/// A test delivery's result, in the web's words.
pub fn test_words(v: &Value) -> String {
    match v["response_status"].as_u64() {
        Some(code) if v["delivered"] == true => format!("Test sent: the receiver answered {code}."),
        Some(code) => format!("Test sent: the receiver answered {code} (not a success)."),
        None => format!(
            "Test not delivered: {}.",
            v["error"].as_str().unwrap_or("no answer")
        ),
    }
}

/// The delivery cycle's result.
pub fn cycle_words(v: &Value) -> String {
    let n = |k: &str| v[k].as_u64().unwrap_or(0);
    format!(
        "Delivery cycle done: {} delivered, {} to retry, {} failed.",
        n("delivered"),
        n("retried"),
        n("failed")
    )
}

/// A subscription's arguments ("account: Checking · category: Dining"), when it has any.
pub fn arguments(s: &Value) -> Option<String> {
    let args = s["arguments"].as_object()?;
    if args.is_empty() {
        return None;
    }
    Some(
        args.iter()
            .map(|(k, v)| {
                let v = match v {
                    Value::Array(a) => words(&Value::Array(a.clone())),
                    Value::String(s) => s.clone(),
                    other => other.to_string(),
                };
                format!("{k}: {v}")
            })
            .collect::<Vec<_>>()
            .join(" · "),
    )
}

/// A subscription's last delivery, and what Purser could not do for it (`true` marks a problem).
pub fn last_delivery(s: &Value, now: i64) -> (String, Vec<(String, bool)>) {
    let when = |k: &str| crate::pages::access::words_clock(s[k].as_str(), now);
    let first = if s["last_delivery_at"].is_string() {
        when("last_delivery_at")
    } else {
        "None yet".into()
    };
    let mut notes = Vec::new();
    if let Some(e) = s["last_error"].as_str() {
        notes.push((format!("Failing: {e}"), true));
    }
    if s["held_since"].is_string() {
        notes.push((format!("Held since {}: Purser cannot read this subscription, so nothing is sent. It resumes with nothing missed when the agent renews it or every Purser process runs with the current key, and ends after 24 hours otherwise.", when("held_since")), true));
    }
    match s["events_unreadable"].as_u64().unwrap_or(0) {
        0 => {}
        1 => notes.push((
            "1 event cannot be read yet: retried for a day.".into(),
            false,
        )),
        n => notes.push((
            format!("{n} events cannot be read yet: retried for a day."),
            false,
        )),
    }
    match s["events_skipped"].as_u64().unwrap_or(0) {
        0 => {}
        1 => notes.push(("1 event skipped: it could not be read.".into(), true)),
        n => notes.push((format!("{n} events skipped: they could not be read."), true)),
    }
    if let Some(reason) = s["end_reason"].as_str() {
        notes.push((
            format!("Ended: {}", crate::kit::values::humanize(reason)),
            false,
        ));
    }
    (first, notes)
}

/// A webhook's events: "All events", or their names.
pub fn hook_events(h: &Value) -> String {
    if list(&h["event_types"]).iter().any(|t| t == "*") {
        "All events".into()
    } else {
        words(&h["event_types"])
    }
}

/// A webhook's facts in one line ("signed · sends Authorization · corrections skipped").
pub fn hook_facts(h: &Value) -> String {
    let f = &h["filters"];
    let mut parts: Vec<String> = Vec::new();
    if !text(f, "account").is_empty() {
        parts.push(format!("account {}", text(f, "account")));
    }
    if !text(f, "category").is_empty() {
        parts.push(format!("category {}", text(f, "category")));
    }
    if !text(f, "min_amount").is_empty() {
        parts.push(format!("at least {}", text(f, "min_amount")));
    }
    if !text(f, "max_amount").is_empty() {
        parts.push(format!("at most {}", text(f, "max_amount")));
    }
    match text(f, "direction") {
        "in" => parts.push("money in".into()),
        "out" => parts.push("money out".into()),
        _ => {}
    }
    if !list(&f["text"]).is_empty() {
        parts.push(format!("text: {}", words(&f["text"])));
    }
    let mut facts = if parts.is_empty() {
        Vec::new()
    } else {
        vec![format!("Only: {}", parts.join(" · "))]
    };
    facts.push(
        if h["has_secret"] == true {
            "signed"
        } else {
            "not signed"
        }
        .into(),
    );
    if h["has_auth_header"] == true {
        facts.push(format!("sends {}", text(h, "auth_header_name")));
    }
    facts.push(
        if h["include_corrections"] == true {
            "corrections included"
        } else {
            "corrections skipped"
        }
        .into(),
    );
    if let Some(agent) = h["openclaw"]["agent_id"].as_str() {
        facts.push(format!("agent {agent}"));
    }
    facts.join(" · ")
}

/// What is wrong with a webhook, in the web's words.
pub fn hook_problems(h: &Value, now: i64) -> Vec<String> {
    let mut out = Vec::new();
    let unreadable = words(&h["unreadable"]);
    if !unreadable.is_empty() {
        out.push(format!(
            "Purser cannot read this webhook's {}: nothing is sent until you set them again.",
            unreadable.replace(", ", " and ")
        ));
    }
    if let Some(since) = h["failing_since"].as_str() {
        let given_up = match h["given_up"].as_u64().unwrap_or(0) {
            0 => String::new(),
            1 => "; 1 delivery given up".into(),
            n => format!("; {n} deliveries given up"),
        };
        out.push(format!(
            "Its receiver has not accepted a delivery since {}{given_up}.",
            crate::pages::access::words_clock(Some(since), now)
        ));
    }
    out
}

/// A delivery's state in words and its tone.
pub fn delivery_state(d: &Value) -> (&'static str, crate::kit::controls::Tone) {
    use crate::kit::controls::Tone;
    if d["skipped_at"].is_string() {
        ("Skipped: unreadable", Tone::Negative)
    } else if d["status"] == "delivered" {
        ("Delivered", Tone::Positive)
    } else if d["status"] == "failed" {
        ("Failed", Tone::Negative)
    } else if d["attempts"].as_u64().unwrap_or(0) > 0 {
        ("Retrying", Tone::Warning)
    } else {
        ("Waiting", Tone::Warning)
    }
}

/// The receiver's answer to a delivery: its HTTP status, or none.
pub fn delivery_answer(d: &Value) -> String {
    d["response_status"]
        .as_u64()
        .map_or_else(|| "None".into(), |c| c.to_string())
}

/// The new address moves the webhook to another host while it carries a credential.
pub fn moved_warning(original: &Value, openclaw: bool, url: &str) -> Option<&'static str> {
    let editing = original["id"].is_string();
    let moved = editing
        && receiver(url).map(|u| u.origin()).ok()
            != receiver(text(original, "url")).map(|u| u.origin()).ok();
    let carries = openclaw || original["has_auth_header"] == true;
    (moved && carries).then_some(if openclaw {
        "The address moves to another host: enter the hook token again, so the one given for the old host is not sent to the new one."
    } else {
        "The address moves to another host: enter the header value again, or remove the header, so the value given for the old host is not sent to the new one."
    })
}

/// Save waits for what the web waits for: unreadable values entered again, a credential given
/// again for a new host.
pub fn blocked(original: &Value, openclaw: bool, fields: &Fields, flags: &Flags) -> bool {
    let get = |k: &str| fields.get(k).map_or("", String::as_str);
    if !list(&original["unreadable"]).is_empty() && !flags.contains("replaced") {
        return true;
    }
    if moved_warning(original, openclaw, get("url")).is_some() {
        let again = if openclaw {
            !get("token").is_empty()
        } else {
            !get("header").is_empty() || flags.contains("remove_header")
        };
        return !again;
    }
    false
}

/// The OpenClaw warning: each event sent starts a charged agent turn.
pub fn charged_turns(chosen: &BTreeSet<String>, types: &[Value]) -> String {
    if chosen.is_empty() {
        return "Choose the events to send. Every event sent starts an agent turn, which your model provider charges for.".into();
    }
    let fired: u64 = types
        .iter()
        .filter(|t| chosen.contains(text(t, "type")))
        .filter_map(|t| t["last_30_days"].as_u64())
        .sum();
    format!(
        "These events fired {fired} {} in the last 30 days (before filters): each one would have started an agent turn, which your model provider charges for.",
        if fired == 1 { "time" } else { "times" }
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn origin_changes_cannot_carry_a_credential() {
        let current = json!({"id":"demo","url":"https://one.example.com/old","has_auth_header":true,"auth_header_name":"Authorization","has_secret":true});
        let mut fields = Fields::from([("url", "https://one.example.com:443/new".into())]);
        let mut flags = Flags::from(["all"]);
        let events = BTreeSet::new();
        let edit = hook(&current, false, &fields, &flags, &events).unwrap();
        for k in ["kind", "auth_header", "secret"] {
            assert!(edit.get(k).is_none())
        }
        fields.insert("url", "https://two.example.com/".into());
        assert!(hook(&current, false, &fields, &flags, &events).is_err());
        flags.insert("remove_header");
        let edit = hook(&current, false, &fields, &flags, &events).unwrap();
        assert_eq!(edit.get("auth_header"), Some(&Value::Null));
        assert!(
            hook(
                &current,
                true,
                &fields,
                &flags,
                &BTreeSet::from(["bill.late".into()])
            )
            .is_err()
        );
    }
    #[test]
    fn origins_are_distinct_https_origins() {
        assert_eq!(
            origins("https://a.example.com, https://a.example.com:443\nhttps://b.example.com:555")
                .unwrap(),
            json!({"event_callback_origins":["https://a.example.com","https://b.example.com:555"]})
        );
        for invalid in [
            "http://a.example.com",
            "https://a.example.com/callback",
            "https://user@a.example.com",
            "https://a.example.com?key=1",
        ] {
            assert!(origins(invalid).is_err())
        }
    }
    #[test]
    fn openclaw_says_each_event_starts_a_charged_turn() {
        let types = [
            json!({"type":"bill.late","last_30_days":3}),
            json!({"type":"budget.over","last_30_days":1}),
        ];
        assert!(charged_turns(&BTreeSet::new(), &types).starts_with("Choose the events"));
        let chosen = BTreeSet::from(["bill.late".to_string()]);
        assert!(charged_turns(&chosen, &types).starts_with("These events fired 3 times"));
    }
    #[test]
    fn a_moved_receiver_waits_for_its_credential_again() {
        let current = json!({"id":"w","url":"https://one.example.com/a","has_auth_header":true});
        let mut fields = Fields::from([("url", "https://two.example.com/a".to_string())]);
        assert!(blocked(&current, false, &fields, &Flags::new()));
        fields.insert("header", "Bearer x".into());
        assert!(!blocked(&current, false, &fields, &Flags::new()));
        assert_eq!(
            test_words(&json!({"delivered":true,"response_status":204})),
            "Test sent: the receiver answered 204."
        );
        assert_eq!(
            test_words(&json!({"delivered":false,"error":"timeout"})),
            "Test not delivered: timeout."
        );
    }
    #[test]
    fn ui_changes_patch_only_edited_fields() {
        let orig = json!({"agent_ui_enabled":true,"agent_ui_name":"Agent","agent_ui_expire_days":7,"agent_ui_icon":null});
        let mut fields = Fields::from([
            ("name", "Agent".into()),
            ("days", "90".into()),
            ("icon", String::new()),
        ]);
        assert_eq!(
            integration(&fields, true, &orig).unwrap(),
            json!({"agent_ui_expire_days":90})
        );
        fields.insert("days", "91".into());
        assert!(integration(&fields, true, &orig).is_err());
    }
}
