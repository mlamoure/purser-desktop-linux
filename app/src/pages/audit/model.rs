use chrono::{DateTime, Duration, Local};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

pub type Filters = BTreeMap<&'static str, String>;
pub const VIEWS: [(&str, &str); 5] = [
    ("sharing", "Data shared"),
    ("changes", "Changes made"),
    ("access", "Access & permissions"),
    ("technical", "Technical activity"),
    ("sessions", "Sessions"),
];
pub const OUTCOMES: [(&str, &str); 7] = [
    ("shared", "Returned by Purser"),
    ("empty", "No matching records"),
    ("denied", "Denied"),
    ("failed", "Failed"),
    ("uncertain", "Delivery uncertain"),
    ("legacy", "Historical entry"),
    ("changed", "Changed"),
];

pub fn text<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or_default()
}
pub fn list(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}
pub fn preset(days: i64) -> Filters {
    let now = Local::now();
    Filters::from([
        ("since", (now - Duration::days(days)).to_rfc3339()),
        ("until", now.to_rfc3339()),
    ])
}
pub fn related(key: &'static str, id: String) -> Filters {
    Filters::from([
        ("view", "technical".into()),
        (key, id),
        ("until", Local::now().to_rfc3339()),
    ])
}
pub fn session(row: &Value) -> Filters {
    let mut q = Filters::from([
        ("since", text(row, "started_at").into()),
        ("until", text(row, "ended_at").into()),
    ]);
    if let Some(id) = row["actor_token_id"].as_str() {
        q.insert("view", "technical".into());
        q.insert("actor_token_id", id.into());
    } else {
        // ActivityFilter has no system-only filter. The legacy audit feed does.
        q.insert("view", "system".into());
    }
    q
}
pub fn validate(q: &mut Filters) -> Result<(), &'static str> {
    let mut since = None;
    for key in ["since", "until"] {
        if let Some(date) = q.get(key) {
            let parsed = DateTime::parse_from_rfc3339(date).map_err(
                |_| "Use a timestamp with a time zone, such as 2026-10-01T09:00:00-04:00.",
            )?;
            if since.is_some_and(|s| s > parsed) {
                return Err("The end must be on or after the start.");
            }
            since = Some(parsed)
        }
    }
    if !q.contains_key("until") {
        q.insert("until", Local::now().to_rfc3339());
    }
    if q["view"] == "sessions" && !q.contains_key("since") {
        return Err("Enter a start time for sessions.");
    }
    Ok(())
}
pub fn path(filters: &Filters, cursor: Option<&str>, export: Option<&str>) -> String {
    let view = filters["view"].as_str();
    let endpoint = match view {
        "sessions" => "/audit/sessions",
        "system" => "/audit",
        _ if export.is_some() => "/audit/export",
        _ => "/audit/activity",
    };
    let mut query = url::form_urlencoded::Serializer::new(String::new());
    for (key, value) in filters {
        if matches!(view, "sessions" | "system")
            && !matches!(*key, "since" | "until" | "actor_token_id")
        {
            continue;
        }
        query.append_pair(key, value);
    }
    if view == "system" {
        query.append_pair("unattributed", "true");
    }
    if let Some(format) = export {
        query.append_pair("format", format);
    } else {
        query.append_pair("limit", "50");
        if let Some(c) = cursor {
            query.append_pair("cursor", c);
        }
    }
    format!("{endpoint}?{}", query.finish())
}
pub fn show(value: Option<&Value>) -> String {
    match value {
        None => "Not present".into(),
        Some(Value::Null) => "Not set".into(),
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(a)) => a
            .iter()
            .map(|v| show(Some(v)))
            .collect::<Vec<_>>()
            .join(", "),
        Some(v) => v.to_string(),
    }
}
pub fn changes(v: &Value) -> Vec<String> {
    let before = v["before"].as_object();
    let after = v["after"].as_object();
    [before, after]
        .into_iter()
        .flatten()
        .flat_map(|m| m.keys())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .filter_map(|key| {
            let old = before.and_then(|m| m.get(key));
            let new = after.and_then(|m| m.get(key));
            (old != new)
                .then(|| format!("{} · {} → {}", key.replace('_', " "), show(old), show(new)))
        })
        .collect()
}
pub const ENTITIES: [(&str, &str); 19] = [
    ("account", "Account information"),
    ("transaction", "Transactions"),
    ("holding", "Holdings"),
    ("forecast", "Cash-flow forecast"),
    ("networth", "Net worth"),
    ("series", "Financial series"),
    ("schedule", "Scheduled transactions"),
    ("memory", "Financial notes"),
    ("rule", "Rules"),
    ("suggestion", "Suggestions"),
    ("position", "Positions"),
    ("lot", "Tax lots"),
    ("award", "Equity awards"),
    ("api_token", "Access token"),
    ("auth", "Sign-in"),
    ("user", "User access"),
    ("config", "Settings"),
    ("system", "System"),
    ("event", "Events"),
];
pub const FIELDS: [(&str, &str); 4] = [
    ("payee", "Merchant names"),
    ("description", "Descriptions"),
    ("amount", "Individual amounts"),
    ("external_ids", "External identifiers"),
];

/// A server code in words, as the web writes it ("bill.late" → "bill late", "a.b" → "A · b").
pub fn words(code: &str) -> String {
    crate::kit::values::humanize(&code.replace('.', " · "))
}

/// What an entry is about: the change it made, or what it read.
pub fn what(r: &Value) -> String {
    if r["kind"] == "change" {
        return words(text(r, "action"));
    }
    let entity = text(r, "entity_type");
    ENTITIES
        .iter()
        .find(|(k, _)| *k == entity)
        .map(|(_, v)| v.to_string())
        .unwrap_or_else(|| words(entity))
}

/// Who acted: the credential's name, and its kind in words.
pub fn who(r: &Value) -> (String, &'static str) {
    let id = &r["identity"];
    let kind = match text(id, "kind") {
        "api" => "Integration",
        "session" => "Browser session",
        _ => "System",
    };
    (id["name"].as_str().unwrap_or("System").to_string(), kind)
}

/// What was shared: "12 transactions · payee, amount".
pub fn contents(r: &Value) -> String {
    let shared = &r["sharing"];
    if shared.is_null() {
        return String::new();
    }
    let mut parts = Vec::new();
    if let Some(n) = shared["record_count"].as_u64() {
        parts.push(format!("{n} {}", text(shared, "count_unit")));
    }
    let types = list(&shared["data_types"])
        .iter()
        .filter_map(Value::as_str)
        .collect::<Vec<_>>();
    if !types.is_empty() {
        parts.push(types.join(", "));
    }
    parts.join(" · ")
}

/// A list of field codes in the web's words.
pub fn field_list(v: &Value) -> String {
    list(v)
        .iter()
        .filter_map(Value::as_str)
        .map(|f| {
            FIELDS
                .iter()
                .find(|(k, _)| *k == f)
                .map(|(_, w)| w.to_string())
                .unwrap_or_else(|| words(f))
        })
        .collect::<Vec<_>>()
        .join(", ")
}

pub fn outcome(code: &str) -> String {
    OUTCOMES
        .iter()
        .find(|(k, _)| *k == code)
        .map(|(_, v)| v.to_string())
        .unwrap_or_else(|| crate::kit::values::humanize(code))
}

/// The start of `day` in the desktop's time zone, and the end of it (as the filter's bounds).
pub fn day_bounds(day: &str, end: bool) -> Option<String> {
    use chrono::TimeZone as _;
    let (y, m, d) = crate::kit::values::ymd(day)?;
    let (h, min, s) = if end { (23, 59, 59) } else { (0, 0, 0) };
    Local
        .with_ymd_and_hms(y, m, d, h, min, s)
        .earliest()
        .map(|t| t.to_rfc3339())
}

/// A bound's day (`YYYY-MM-DD`) in the desktop's time zone, for the date field.
pub fn day_of(ts: &str) -> Option<String> {
    DateTime::parse_from_rfc3339(ts)
        .ok()
        .map(|t| t.with_timezone(&Local).format("%Y-%m-%d").to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn export_uses_frozen_query_without_page_limits() {
        let mut q = related("request_id", "abc".into());
        assert!(!q.contains_key("since"));
        q.insert("data_type", "A&B".into());
        let page = path(&q, Some("x/+"), None);
        let export = path(&q, None, Some("csv"));
        assert!(page.ends_with("&limit=50&cursor=x%2F%2B"));
        assert_eq!(
            page.replace("/activity", "/export")
                .replace("limit=50&cursor=x%2F%2B", "format=csv"),
            export
        );
        assert!(export.contains("data_type=A%26B"));
    }
    #[test]
    fn session_never_widens_to_other_actors() {
        let mut row = json!({"started_at":"a","ended_at":"b","actor_token_id":null});
        assert_eq!(
            path(&session(&row), None, None),
            "/audit?since=a&until=b&unattributed=true&limit=50"
        );
        row["actor_token_id"] = json!("actor");
        assert_eq!(
            path(&session(&row), None, None),
            "/audit/activity?actor_token_id=actor&since=a&until=b&view=technical&limit=50"
        );
    }
    #[test]
    fn dates_include_timezone_and_are_ordered() {
        let mut q = related("actor_token_id", "id".into());
        q.insert("since", "2026-01-01T00:00:00".into());
        assert!(validate(&mut q).is_err());
        q.insert("since", "2026-01-01T00:00:00-04:00".into());
        q.insert("until", "2026-01-01T03:59:59Z".into());
        assert!(validate(&mut q).is_err());
        q.insert("until", "2026-01-01T04:00:00Z".into());
        assert!(validate(&mut q).is_ok());
    }
    #[test]
    fn a_day_filters_from_its_start_to_its_end() {
        let from = day_bounds("2026-12-01", false).unwrap();
        let to = day_bounds("2026-12-01", true).unwrap();
        assert!(from.starts_with("2026-12-01T00:00:00"));
        assert!(to.starts_with("2026-12-01T23:59:59"));
        assert_eq!(day_of(&from).as_deref(), Some("2026-12-01"));
        assert_eq!(
            what(&json!({"kind":"read","entity_type":"transaction"})),
            "Transactions"
        );
        assert_eq!(outcome("uncertain"), "Delivery uncertain");
    }
    #[test]
    fn missing_null_and_unchanged_are_distinct() {
        assert_eq!(
            changes(&json!({"before":{"same":1,"old":true},"after":{"same":1,"new":null}})),
            ["new · Not present → Not set", "old · true → Not present"]
        );
    }
}
