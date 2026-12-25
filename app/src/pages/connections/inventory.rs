//! What the bank feeds say, in the web's words (`pages/settings/Connections.tsx`): each
//! connection's banks and their accounts (the inventory, `GET /connections/inventory`, joined
//! with an administrator's discovery rows, `GET /connections/{id}/discovered`), and the one
//! line a connection or the Settings list leads with. UI-free.

use crate::kit::values::{self, plural};
use serde_json::Value;

fn s(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}
fn list(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}

/// One bank account: what the inventory says (every session) and the discovery row (an
/// administrator's: balances, drift, mapping) when there is one.
#[derive(Clone, Debug, Default)]
pub struct AccountRow {
    pub inv: Option<Value>,
    pub disc: Option<Value>,
}

impl AccountRow {
    /// Not in Purser yet: neither mapped nor ignored.
    pub fn waiting(&self) -> bool {
        match (&self.disc, &self.inv) {
            (Some(d), _) => d["mapped_account_id"].is_null() && d["ignored"] != true,
            (None, Some(i)) => i["account"].is_null() && i["ignored"] != true,
            _ => false,
        }
    }
    pub fn ignored(&self) -> bool {
        self.disc
            .as_ref()
            .or(self.inv.as_ref())
            .is_some_and(|v| v["ignored"] == true)
    }
    /// Its bank balance has not updated for longer than the server's stale days.
    pub fn stale(&self) -> bool {
        self.inv
            .as_ref()
            .is_some_and(|i| i["stale"] == true && i["connected"] == true)
    }
    /// The account's name at the bank.
    pub fn name(&self) -> String {
        let d = self.disc.as_ref();
        let i = self.inv.as_ref();
        [
            d.map(|d| s(&d["name"])),
            i.map(|i| s(&i["name"])),
            d.map(|d| s(&d["external_id"])),
        ]
        .into_iter()
        .flatten()
        .find(|n| !n.is_empty())
        .unwrap_or("Unnamed account")
        .to_string()
    }
    /// The ledger path of the Purser account it feeds, if any.
    pub fn path(&self) -> Option<&str> {
        let d = self.disc.as_ref().map(|d| s(&d["mapped_account_path"]));
        let i = self.inv.as_ref().map(|i| s(&i["account"]));
        d.into_iter().chain(i).find(|p| !p.is_empty())
    }
}

/// One bank login and its accounts.
#[derive(Clone, Debug, Default)]
pub struct BankGroup {
    pub key: String,
    pub name: String,
    /// "login 2" when several logins share the bank's name.
    pub label: Option<String>,
    /// The login's issue (`{code, message}`), if any.
    pub issue: Option<Value>,
    /// What the person does about it: `repair`, `link_again`, or nothing.
    pub action: Option<String>,
    /// A Plaid link's bank or card accounts this version does not read.
    pub other_accounts: u64,
    pub rows: Vec<AccountRow>,
}

impl BankGroup {
    /// A login that needs the person: a SimpleFIN sign-in again, or a Plaid link to repair or
    /// link again.
    pub fn needs_login(&self) -> bool {
        matches!(self.action.as_deref(), Some("repair" | "link_again"))
            || self
                .issue
                .as_ref()
                .is_some_and(|i| s(&i["code"]).starts_with("con.auth"))
    }

    /// What the person does about the login, or its error, or how many accounts it has (the
    /// web's line beside the bank's name).
    pub fn words(&self) -> String {
        match self.action.as_deref() {
            Some("repair") => {
                "Repair this Plaid link; its accounts stop updating until you do.".into()
            }
            Some("link_again") => "Plaid no longer has this link. Link it again through Plaid \
                                   to resume updates."
                .into(),
            _ if self.needs_login() => "Log in to this bank again in SimpleFIN Bridge; its \
                                        accounts stop updating until you do."
                .into(),
            _ => match &self.issue {
                Some(issue) => s(&issue["message"]).to_string(),
                None => plural(self.rows.len() as i64, "account", "accounts"),
            },
        }
    }
}

/// The inventory's bank logins, each with its accounts, joined with the discovery rows by
/// account id (the web's `bankGroups`). Banks that need the person come first, then banks with
/// an account waiting; inside a bank, waiting accounts first and ignored ones last.
pub fn bank_groups(inventory: &Value, discovered: &[Value]) -> Vec<BankGroup> {
    let mut groups: Vec<BankGroup> = Vec::new();
    // (group, row) of the first row carrying each external id.
    let mut by_id: Vec<(String, usize, usize)> = Vec::new();
    for (i, login) in list(&inventory["logins"]).iter().enumerate() {
        let key = match s(&login["conn_id"]) {
            "" => format!("login-{i}"),
            id => id.to_string(),
        };
        let mut group = BankGroup {
            name: match s(&login["institution"]) {
                "" => "Unknown bank".into(),
                n => n.into(),
            },
            issue: (!login["issue"].is_null()).then(|| login["issue"].clone()),
            action: login["action"].as_str().map(str::to_string),
            other_accounts: login["other_accounts"].as_u64().unwrap_or(0),
            key,
            ..BankGroup::default()
        };
        for inv in list(&login["accounts"]) {
            let id = s(&inv["external_id"]);
            if !id.is_empty() && !by_id.iter().any(|(k, ..)| k == id) {
                by_id.push((id.into(), groups.len(), group.rows.len()));
            }
            group.rows.push(AccountRow {
                inv: Some(inv.clone()),
                disc: None,
            });
        }
        groups.push(group);
    }
    for disc in discovered {
        let id = s(&disc["external_id"]);
        if let Some((_, g, r)) = by_id.iter().find(|(k, ..)| k == id) {
            let row = &mut groups[*g].rows[*r];
            if row.disc.is_none() {
                row.disc = Some(disc.clone());
                continue;
            }
        }
        let key = match s(&disc["conn_id"]) {
            "" => format!("bank-{}", s(&disc["org"])),
            id => id.to_string(),
        };
        let ix = match groups.iter().position(|g| g.key == key) {
            Some(ix) => ix,
            None => {
                groups.push(BankGroup {
                    name: match s(&disc["org"]) {
                        "" => "Unknown bank".into(),
                        n => n.into(),
                    },
                    key,
                    ..BankGroup::default()
                });
                groups.len() - 1
            }
        };
        groups[ix].rows.push(AccountRow {
            inv: None,
            disc: Some(disc.clone()),
        });
    }
    let names: Vec<String> = groups.iter().map(|g| g.name.clone()).collect();
    for (i, g) in groups.iter_mut().enumerate() {
        if names.iter().filter(|n| **n == g.name).count() > 1 {
            let n = names[..=i].iter().filter(|n| **n == g.name).count();
            g.label = Some(format!("login {n}"));
        }
    }
    let row_rank = |r: &AccountRow| {
        if r.waiting() {
            0
        } else if r.ignored() {
            2
        } else {
            1
        }
    };
    for g in &mut groups {
        g.rows.sort_by_key(row_rank);
    }
    let group_rank = |g: &BankGroup| {
        if g.issue.is_some() {
            0
        } else if g.rows.iter().any(AccountRow::waiting) {
            1
        } else {
            2
        }
    };
    groups.sort_by_key(group_rank);
    groups
}

/// How a state reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Ok,
    Warn,
    Bad,
    Quiet,
}

/// A line and its tone.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct State {
    pub text: String,
    pub tone: Tone,
}

impl State {
    pub fn new(text: impl Into<String>, tone: Tone) -> Self {
        State {
            text: text.into(),
            tone,
        }
    }
}

/// What the latest sync reported that no bank or account row shows (the web's
/// `otherMessages`): general messages, plain strings, an issue for a login the inventory does
/// not list; each with its code.
pub fn other_messages(connection: &Value, groups: &[BankGroup]) -> Vec<String> {
    let mut shown: Vec<&str> = Vec::new();
    for g in groups {
        if let Some(i) = &g.issue {
            shown.push(s(&i["message"]));
        }
        for r in &g.rows {
            if let Some(i) = r.inv.as_ref().filter(|i| !i["issue"].is_null()) {
                shown.push(s(&i["issue"]["message"]));
            }
        }
    }
    let issues = list(&connection["last_issues"]);
    if issues.is_empty() {
        return list(&connection["last_errors"])
            .iter()
            .map(|e| s(e).to_string())
            .filter(|e| !e.is_empty())
            .collect();
    }
    issues
        .iter()
        .filter(|i| !shown.contains(&s(&i["msg"])))
        .map(|i| match s(&i["code"]) {
            "" | "gen." => s(&i["msg"]).to_string(),
            code => format!("{code}: {}", s(&i["msg"])),
        })
        .collect()
}

/// The problems of a set of banks, worst first, as the web's summary badges say them; empty
/// when all is well.
pub fn problems(groups: &[BankGroup], refused: Option<&str>, stale_days: &Value) -> Vec<State> {
    let rows: Vec<&AccountRow> = groups.iter().flat_map(|g| &g.rows).collect();
    let login = groups.iter().filter(|g| g.needs_login()).count() as i64;
    let failing = groups
        .iter()
        .filter(|g| g.issue.is_some() && !g.needs_login())
        .count() as i64;
    let waiting = rows.iter().filter(|r| r.waiting()).count() as i64;
    let stale = rows.iter().filter(|r| r.stale()).count() as i64;
    let mut out = Vec::new();
    if let Some(refused) = refused.filter(|r| !r.is_empty()) {
        out.push(State::new(refused, Tone::Bad));
    }
    if login > 0 {
        out.push(State::new(
            format!(
                "{} need{} a new login",
                plural(login, "bank", "banks"),
                if login == 1 { "s" } else { "" }
            ),
            Tone::Bad,
        ));
    }
    if failing > 0 {
        out.push(State::new(
            format!(
                "{} report{} an error",
                plural(failing, "bank", "banks"),
                if failing == 1 { "s" } else { "" }
            ),
            Tone::Warn,
        ));
    }
    if waiting > 0 {
        out.push(State::new(
            format!(
                "{} not in Purser yet",
                plural(waiting, "account", "accounts")
            ),
            Tone::Warn,
        ));
    }
    if stale > 0 {
        let days = match stale_days {
            Value::Number(n) => n.to_string(),
            _ => "a few".into(),
        };
        out.push(State::new(
            format!(
                "{} not updated in over {days} days",
                plural(stale, "account", "accounts")
            ),
            Tone::Warn,
        ));
    }
    out
}

/// "every day at 6:30 AM", in the household time zone (the web's `scheduleWords`).
pub fn schedule_words(schedule: &Value) -> String {
    match s(&schedule["preset"]) {
        "hourly" => "every hour".into(),
        "every_6h" => "every 6 hours".into(),
        "every_12h" => "every 12 hours".into(),
        _ => format!(
            "every day at {}",
            clock(
                schedule["hour"].as_u64().unwrap_or(6),
                schedule["minute"].as_u64().unwrap_or(30)
            )
        ),
    }
}

/// A clock time in words: "6:30 AM".
pub fn clock(hour: u64, minute: u64) -> String {
    let h12 = match hour % 12 {
        0 => 12,
        h => h,
    };
    format!("{h12}:{minute:02} {}", if hour < 12 { "AM" } else { "PM" })
}

/// The Settings list's line for Connections (the web's `ConnectionsRow`): the problem the
/// Connections page leads with, else how long ago the last sync was; and the detail line
/// (how many connections and accounts, and the schedule when `/config` was read).
pub fn overview(
    connections: &Value,
    inventory: &Value,
    config: &Value,
    now: i64,
) -> (Option<String>, Option<State>) {
    let Some(all) = connections.as_array() else {
        return (None, None);
    };
    let live: Vec<&Value> = all.iter().filter(|c| c["status"] != "disabled").collect();
    if live.is_empty() {
        return (None, Some(State::new("No bank connected", Tone::Quiet)));
    }
    let n = live.len() as i64;
    let schedule = match &config["values"]["sync_schedule"] {
        Value::Null => String::new(),
        sync => format!(
            " Purser checks {} {}.",
            if n == 1 { "it" } else { "them" },
            schedule_words(sync)
        ),
    };
    let connections_words = plural(n, "bank connection", "bank connections");
    let mut state = None;
    let detail = match inventory.as_array() {
        Some(inv) => {
            let accounts = inv
                .iter()
                .flat_map(|c| list(&c["logins"]))
                .flat_map(|l| list(&l["accounts"]))
                .filter(|a| a["connected"] == true && !a["account"].is_null())
                .count() as i64;
            let groups: Vec<BankGroup> = inv.iter().flat_map(|i| bank_groups(i, &[])).collect();
            let refused = inv
                .iter()
                .find_map(|c| c["access_refused"].as_str().filter(|r| !r.is_empty()));
            let stale_days = inv.first().map_or(&Value::Null, |c| &c["stale_days"]);
            state = problems(&groups, refused, stale_days).into_iter().next();
            format!(
                "{connections_words} with {}.{schedule}",
                plural(accounts, "account", "accounts")
            )
        }
        None => format!("{connections_words}.{schedule}"),
    };
    let state = state.unwrap_or_else(|| {
        let latest = live
            .iter()
            .filter_map(|c| crate::accounts::parse_timestamp(s(&c["last_fetch_at"])))
            .max();
        match latest {
            Some(at) => State::new(
                format!("Synced {}", values::relative_time(at, now)),
                Tone::Ok,
            ),
            None => State::new("Not synced yet", Tone::Quiet),
        }
    });
    (Some(detail), Some(state))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn inventory() -> Value {
        json!({
            "connection_id": "c1",
            "stale_days": 4,
            "access_refused": null,
            "logins": [
                {"conn_id": "l1", "institution": "Example Bank", "issue": null, "action": null,
                 "accounts": [
                    {"external_id": "a1", "name": "Checking", "account": "assets.checking",
                     "connected": true, "stale": false},
                    {"external_id": "a2", "name": "Rewards Visa", "account": null,
                     "connected": true, "stale": false}
                 ]},
                {"conn_id": "l2", "institution": "Example Credit Union",
                 "issue": {"code": "con.auth", "message": "Sign in again."}, "action": null,
                 "accounts": [
                    {"external_id": "b1", "name": "Share Savings", "account": "assets.savings",
                     "connected": true, "stale": true}
                 ]}
            ]
        })
    }

    #[test]
    fn banks_that_need_the_person_come_first_and_waiting_accounts_lead_their_bank() {
        let groups = bank_groups(&inventory(), &[]);
        assert_eq!(groups[0].name, "Example Credit Union");
        assert!(groups[0].needs_login());
        assert_eq!(
            groups[0].words(),
            "Log in to this bank again in SimpleFIN Bridge; its accounts stop updating until you do."
        );
        assert_eq!(groups[1].rows[0].name(), "Rewards Visa");
        assert!(groups[1].rows[0].waiting());
        assert_eq!(groups[1].words(), "2 accounts");
    }

    #[test]
    fn a_discovery_row_joins_its_inventory_row_by_account_id() {
        let disc = [
            json!({"external_id": "a2", "name": "Rewards Visa", "mapped_account_id": null,
                   "ignored": true}),
            json!({"external_id": "z9", "org": "Other Bank", "name": "Loan"}),
        ];
        let groups = bank_groups(&inventory(), &disc);
        let bank = groups.iter().find(|g| g.name == "Example Bank").unwrap();
        assert!(bank.rows.iter().any(|r| r.ignored()));
        assert!(groups.iter().any(|g| g.name == "Other Bank"));
    }

    #[test]
    fn problems_worst_first_in_the_webs_words() {
        let groups = bank_groups(&inventory(), &[]);
        let p = problems(&groups, None, &json!(4));
        let words: Vec<&str> = p.iter().map(|s| s.text.as_str()).collect();
        assert_eq!(
            words,
            [
                "1 bank needs a new login",
                "1 account not in Purser yet",
                "1 account not updated in over 4 days"
            ]
        );
        let refused = problems(
            &groups,
            Some("SimpleFIN refused Purser's access."),
            &json!(4),
        );
        assert_eq!(refused[0].tone, Tone::Bad);
    }

    #[test]
    fn the_settings_line_for_connections() {
        let connections = json!([{"id": "c1", "status": "active",
                                  "last_fetch_at": "2026-12-24T06:30:00Z"}]);
        let config =
            json!({"values": {"sync_schedule": {"preset": "daily", "hour": 6, "minute": 30}}});
        let (detail, state) = overview(&connections, &json!([inventory()]), &config, 0);
        assert_eq!(
            detail.unwrap(),
            "1 bank connection with 2 accounts. Purser checks it every day at 6:30 AM."
        );
        assert_eq!(state.unwrap().text, "1 bank needs a new login");
        let (_, none) = overview(&json!([]), &Value::Null, &Value::Null, 0);
        assert_eq!(none.unwrap().text, "No bank connected");
        let now = crate::accounts::parse_timestamp("2026-12-24T07:00:00Z").unwrap();
        let (_, synced) = overview(&connections, &json!([]), &Value::Null, now);
        assert_eq!(
            synced.unwrap(),
            State::new("Synced 30 minutes ago", Tone::Ok)
        );
    }

    #[test]
    fn schedule_and_clock_words() {
        assert_eq!(
            schedule_words(&json!({"preset": "every_6h"})),
            "every 6 hours"
        );
        assert_eq!(clock(0, 5), "12:05 AM");
        assert_eq!(clock(13, 0), "1:00 PM");
    }

    #[test]
    fn messages_the_rows_do_not_show() {
        let groups = bank_groups(&inventory(), &[]);
        let c = json!({"last_issues": [
            {"code": "con.auth", "msg": "Sign in again."},
            {"code": "gen.", "msg": "Bridge was slow."},
            {"code": "acct.x", "msg": "Odd account."}
        ]});
        assert_eq!(
            other_messages(&c, &groups),
            ["Bridge was slow.", "acct.x: Odd account."]
        );
        let old = json!({"last_issues": [], "last_errors": ["Timeout"]});
        assert_eq!(other_messages(&old, &groups), ["Timeout"]);
    }
}
