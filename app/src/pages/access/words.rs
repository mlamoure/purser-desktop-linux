//! What the access pages say, in the web's words (`pages/settings/Users.tsx`, `Tokens.tsx`,
//! `SignedInDevices.tsx`, `ChangePassword.tsx`, `components/ConnectDevice.tsx`,
//! `pages/wizard/ClientInstructions.tsx`). UI-free, so the tests read every sentence.
use crate::kit::{notice, values};
use crate::net::NetError;
use serde_json::{Value, json};

/// The scopes a token may carry, each with the web's help.
pub const SCOPES: [(&str, &str); 3] = [
    ("read", "Read everything (accounts, transactions, reports)"),
    (
        "write",
        "Act for you: create and edit transactions, rules, scheduled transactions and matches (audited, reversible)",
    ),
    ("admin", "Manage users, tokens, connections"),
];

/// When a new token stops working (the web's `EXPIRY_CHOICES`): days, or never.
pub const EXPIRY: [(&str, &str); 4] = [
    ("never", "Never"),
    ("30", "30 days"),
    ("90", "90 days"),
    ("365", "1 year"),
];

/// The `expires_at` a choice of [`EXPIRY`] sends, `now` (Unix seconds) plus its days; `None` for
/// never.
pub fn expires_at(choice: &str, now: i64) -> Option<String> {
    let days: i64 = choice.parse().ok()?;
    let at = chrono::DateTime::from_timestamp(now + days * 86_400, 0)?;
    Some(at.to_rfc3339_opts(chrono::SecondsFormat::Secs, true))
}

/// A server timestamp on the clock ("Today 9:42 PM", "Dec 19, 6:30 AM"), or "never".
pub fn clock(ts: Option<&str>, now: i64) -> String {
    let Some(ts) = ts.filter(|s| !s.is_empty()) else {
        return "Never".into();
    };
    match crate::accounts::parse_timestamp(ts) {
        // Without the desktop's time zone, the clock in UTC (never "just now" for a future time).
        Some(unix) => values::local_time(unix, now)
            .or_else(|| values::time_in(unix, now, &chrono::Utc).map(|t| format!("{t} UTC")))
            .unwrap_or_else(|| ts.into()),
        None => ts.into(),
    }
}

/// When something was last used, where recency is the point: "5 minutes ago", or "never".
pub fn ago(ts: Option<&str>, now: i64) -> String {
    match ts
        .filter(|s| !s.is_empty())
        .and_then(crate::accounts::parse_timestamp)
    {
        Some(unix) => values::relative_time(unix, now),
        None if ts.is_some_and(|s| !s.is_empty()) => ts.unwrap_or_default().into(),
        None => "Never".into(),
    }
}

/// The day of a server timestamp on this computer's calendar ("Dec 24, 2026").
fn local_day(ts: &str) -> String {
    crate::accounts::parse_timestamp(ts)
        .and_then(|unix| chrono::DateTime::from_timestamp(unix, 0))
        .map(|t| t.with_timezone(&chrono::Local).date_naive().to_string())
        .map_or_else(|| ts.into(), |day| values::date(&day))
}

/// Whether a timestamp is at or before `now`.
pub fn past(ts: Option<&str>, now: i64) -> bool {
    ts.and_then(crate::accounts::parse_timestamp)
        .is_some_and(|t| t <= now)
}

/// A role in words.
pub fn role(code: &str) -> &'static str {
    match code {
        "admin" => "Administrator",
        _ => "Member",
    }
}

/// Whether an administrator disabled this user.
pub fn disabled(v: &Value) -> bool {
    v["disabled_at"].is_string()
}

/// Whether the server can disable and enable people: it sends `disabled_at` (null for an enabled
/// one) and `api_tokens` with every user. Release 2026.12.9 sends neither and has no such action.
pub fn can_disable(v: &Value) -> bool {
    v.get("disabled_at").is_some() && v["api_tokens"].is_array()
}

/// How a user signs in, as the web's badges say it: "Password", "SSO", "Code not used yet",
/// "Code expired". Until a code is used, no password of theirs works. A disabled user has only
/// "Disabled": no way of signing in works.
pub fn sign_in(v: &Value, now: i64) -> Vec<&'static str> {
    if disabled(v) {
        return vec!["Disabled"];
    }
    let mut words = Vec::new();
    match v["password_reset_expires_at"].as_str() {
        Some(until) if past(Some(until), now) => words.push("Code expired"),
        Some(_) => words.push("Code not used yet"),
        None if v["has_password"] == true => words.push("Password"),
        None => {}
    }
    if v["has_oidc"] == true {
        words.push("SSO");
    }
    if words.is_empty() {
        words.push("No sign-in yet");
    }
    words
}

/// The explainer for a disabled user or a pending code (the web's hint on its badge).
pub fn sign_in_hint(v: &Value, now: i64) -> Option<String> {
    if let Some(at) = v["disabled_at"].as_str() {
        return Some(format!(
            "Disabled on {}. They cannot sign in.",
            local_day(at)
        ));
    }
    let until = v["password_reset_expires_at"].as_str()?;
    Some(if past(Some(until), now) {
        "Their last one-time code expired unused. If they cannot sign in, choose Reset password… for a new one.".into()
    } else {
        format!(
            "They have a one-time code, which works until {}.",
            clock(Some(until), now)
        )
    })
}

/// Why a one-time code was issued.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    Added,
    Reset,
    Enabled,
}

/// A one-time code just issued, for a user just added, a reset or a user enabled again (the web's
/// `CodePanel`).
#[derive(Clone, Debug, PartialEq)]
pub struct Issued {
    pub why: Why,
    /// They can also sign in through SSO.
    pub sso: bool,
    pub email: String,
    pub code: String,
    pub url: String,
    pub expires_at: String,
}

impl Issued {
    /// From the answer to Add user, Reset password or Enable; an SSO-only user has none.
    pub fn from_answer(v: &Value, email: &str, why: Why) -> Option<Self> {
        Some(Issued {
            why,
            sso: v["has_oidc"] == true,
            email: v["email"].as_str().unwrap_or(email).to_string(),
            code: v["reset_code"].as_str()?.to_string(),
            url: v["reset_url"].as_str().unwrap_or_default().to_string(),
            expires_at: v["expires_at"].as_str().unwrap_or_default().to_string(),
        })
    }

    pub fn title(&self) -> String {
        format!("One-time code for {}, shown once:", self.email)
    }

    pub fn what_happened(&self) -> String {
        let first = match self.why {
            Why::Reset => {
                "Their old password no longer works, and they were signed out everywhere."
            }
            Why::Added => "They have no password until they use this code.",
            Why::Enabled if self.sso => {
                "They choose a new password with this code. Single sign-on works without the code."
            }
            Why::Enabled => "They choose a new password with this code.",
        };
        format!("{first} Give them this code and this address: {}", self.url)
    }

    pub fn how_long(&self, now: i64) -> String {
        format!(
            "There they enter their email, the code and a password of their choice; you never see the password. The code works once, until {}. If it expires or gets lost, choose Reset password… on their row for a new one.",
            clock(Some(&self.expires_at), now)
        )
    }
}

pub fn reset_prompt(email: &str) -> String {
    format!(
        "Reset the password of {email}? Their old password stops working and they are signed out everywhere, at once. You get a one-time code to give them, and they choose a new password with it. Their API tokens keep working."
    )
}

/// Before Disable (the web's `disableQuestion`): what ends, what stays, and what to look at.
pub fn disable_prompt(v: &Value) -> String {
    let mut parts = vec![format!(
        "Disable {}? They are signed out everywhere, at once, and cannot sign in until you enable them again. Everything they entered stays.",
        text(v, "email")
    )];
    let tokens: Vec<&str> = v["api_tokens"]
        .as_array()
        .map(|t| t.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    if !tokens.is_empty() {
        parts.push(format!(
            "These API tokens stop working for good, with the agents and scripts that use them: {}. To keep one running, first create a new token for it under your own account.",
            tokens.join(", ")
        ));
    }
    parts.push(
        if v["role"] == "admin" {
            "Webhooks they set up keep sending. Check them in Settings."
        } else {
            "An API token an administrator gave them keeps working. The administrator who created it can revoke it in Settings, Agents & API."
        }
        .into(),
    );
    parts.join("\n\n")
}

/// Before Enable (the web's `enableQuestion`): how they sign in again.
pub fn enable_prompt(v: &Value) -> String {
    let email = text(v, "email");
    let mut words = if v["has_password"] == true {
        format!(
            "Enable {email}? They can sign in again. You get a one-time code to give them, and they choose a new password with it."
        )
    } else {
        format!("Enable {email}? They can sign in again with single sign-on.")
    };
    if v["has_password"] == true && v["has_oidc"] == true {
        words.push_str(" Single sign-on works without the code.");
    }
    if v["role"] == "admin" {
        words.push_str(" Their old API tokens stay revoked.");
    }
    words
}

pub fn unlink_prompt(email: &str) -> String {
    format!(
        "Unlink SSO for {email}? Their next SSO sign-in with this verified email links the account again, from any identity."
    )
}

pub fn revoke_token_prompt(name: &str) -> String {
    format!(
        "Revoke the token \"{name}\"? Anything using it loses access immediately. This cannot be undone."
    )
}

/// Signing a device out (the web's `revokePrompt`): this device, or another one.
pub fn sign_out_prompt(v: &Value, admin: bool) -> String {
    if v["is_current"] == true {
        return "Sign out this device? Purser asks you to sign in again.".into();
    }
    let whose = if admin {
        format!(" ({})", text(v, "user_email"))
    } else {
        String::new()
    };
    format!(
        "Sign out {} on {}{whose}? It must sign in again to reach Purser.",
        text(v, "client_name"),
        text(v, "device_name")
    )
}

/// After a password change: the web's "Password changed." with the sign-ins it ended.
pub fn password_changed(ended: u64) -> String {
    match ended {
        0 => "Password changed.".into(),
        1 => "Password changed. 1 other sign-in was signed out.".into(),
        n => format!("Password changed. {n} other sign-ins were signed out."),
    }
}

/// Why a form's main button cannot run yet (the web never disables silently).
pub fn password_hint(current: &str, new: &str, again: &str) -> Option<&'static str> {
    if current.is_empty() {
        Some("Enter your current password.")
    } else if new.chars().count() < 8 {
        Some("The new password needs at least 8 characters.")
    } else if new != again {
        Some("The two new passwords are not the same.")
    } else {
        None
    }
}

pub fn token_hint(name: &str, scopes: &[&str]) -> Option<&'static str> {
    if name.trim().is_empty() {
        Some("Enter a token name.")
    } else if scopes.is_empty() {
        Some("Choose at least one scope.")
    } else {
        None
    }
}

/// A request that carries a password (or answers about one): only the status and the stable
/// permission code are read, never the server's text, which can echo the submitted field.
pub fn access_problem(error: &NetError, password: bool) -> &'static str {
    match error {
        e if notice::must_sign_in_again(e) => notice::SIGN_IN_AGAIN,
        NetError::Status(403, _) if password => "Check your current password.",
        NetError::Status(403, _) => "Your account does not have permission for this action.",
        NetError::Status(409, _) if password => {
            "You sign in through SSO, so you have no Purser password to change."
        }
        NetError::Status(409, _) => {
            "Something changed in the meantime. Reload and check the selected user or device."
        }
        NetError::Status(422, _) if password => {
            "Check the form values. New passwords must have at least eight characters."
        }
        NetError::Status(422, _) => "Check the form values.",
        NetError::Status(429, _) => "Too many attempts. Wait before trying again.",
        NetError::Unauthorized | NetError::InvalidGrant(_) => "Sign in again to manage access.",
        _ => "Could not confirm the result. Check your connection and reload before retrying.",
    }
}

fn text<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap_or_default()
}

/// The device list's empty state, and the others'.
pub const NO_DEVICES: &str = "No signed-in devices.";
pub const NO_TOKENS: &str =
    "No API tokens yet. Create one for each agent or script that reaches Purser.";
pub const NO_USERS: &str = "No users yet.";

pub const DEVICES_HELP_ADMIN: &str = "Every browser and app signed in to Purser, for every user. Signing one out ends its access at once; it must sign in again. Your password is on Your account.";
pub const DEVICES_HELP: &str = "Every browser and app signed in to Purser as you. Signing one out ends its access at once; it must sign in again. Your password is on Your account.";
pub const TOKENS_HELP: &str = "Long-lived credentials for agents and integrations (MCP, scripts).";
pub const TOKENS_ADVICE: &str = "For agents, the recommended scopes are read + write: your agent acts for you. Every write it makes is attributed to its token in the audit log and can be reversed, and when it acts on its own idea it proposes instead, so you decide. A token with the admin scope can create other tokens, so give admin only to something you trust with everything.";
pub const TOKENS_MEMBER: &str = "Only an admin can create API tokens; the admin who gives you one can tell you the address agents connect to. You can sign out your other browsers and apps under Signed-in devices.";
pub const REPLACE_HELP: &str = "The new credential keeps the same integration in audit history. Update the integrator, then revoke the old credential; it remains valid until you do.";
pub const PASSWORD_HELP: &str = "Your other browsers are signed out, and this app signs in again. Your API tokens keep working: revoke any you do not recognize. Never chose a password, or forgot it? An administrator can give you a one-time code.";
pub const SSO_ONLY: &str = "You sign in through SSO, so you have no Purser password to change.";
pub const ADD_USER_HELP: &str =
    "You get a one-time code to give them. They choose their own password with it.";
pub const SSO_USER_HELP: &str = "They get no password and no code; they sign in through SSO.";
pub const CONNECT_HELP: &str = "To use a Purser app on another computer or a phone, scan this code or open the link there. The app then signs in to Purser in your browser.";

/// What Connect a device says about trust (the web's two paragraphs, or one).
pub fn connect_trust(v: &Value) -> Vec<String> {
    if v["trust"] == "purser_ca" {
        vec![
            format!(
                "The app connects to {} and trusts only Purser's own certificate authority, whose fingerprint is in the link: {}. A browser opened at that address warns; keep using this one. Never add Purser's certificate to your computer's, phone's or browser's trusted certificates: it would then be trusted for every website, not only for Purser.",
                text(v, "url"),
                text(v, "fingerprint")
            ),
            "This page reaches you over the network. To check the fingerprint without trusting it, run purser admin connect-link on the machine Purser runs on, and compare it with the one the app shows.".into(),
        ]
    } else {
        vec![format!(
            "The app connects to {} and checks its certificate the ordinary way.",
            text(v, "url")
        )]
    }
}

/// The MCP clients Purser documents, in the web's order.
pub const CLIENTS: [(&str, &str); 7] = [
    ("claude-code", "Claude Code"),
    ("claude-desktop", "Claude Desktop"),
    ("codex", "Codex"),
    ("gemini", "Gemini"),
    ("openclaw", "OpenClaw"),
    ("muse", "Meta Muse"),
    ("other", "Other"),
];

/// One client's setup: what to do, the snippets to paste (each with its Copy), and a note.
#[derive(Debug, PartialEq)]
pub struct Setup {
    pub steps: Vec<(String, Option<String>)>,
    pub note: String,
}

/// Plain HTTP on a host other than this machine: the `mcp-remote` bridge refuses it unless told.
pub fn needs_allow_http(mcp_url: &str) -> bool {
    url::Url::parse(mcp_url).is_ok_and(|u| {
        u.scheme() == "http"
            && !matches!(
                u.host_str(),
                Some("localhost" | "127.0.0.1" | "[::1]" | "::1")
            )
    })
}

/// Stands in for the tailnet address when Purser's own is not https.
const EXAMPLE_TAILNET_MCP_URL: &str = "https://purser.example.ts.net/mcp";

fn is_https(mcp_url: &str) -> bool {
    url::Url::parse(mcp_url).is_ok_and(|u| u.scheme() == "https")
}

/// The chat message that has Muse build its own connector. It never holds the token: Muse asks
/// for that in a prompt of its own, outside the chat.
fn muse_message(mcp_url: &str) -> String {
    format!(
        "Connect to my Purser, the self-hosted personal finance app I run at home. It is on my tailnet and offers an MCP server over streamable HTTP at {mcp_url}, signed in with an API token sent as an Authorization: Bearer header. Build a custom connector for it. Ask me for the token through your secure credential prompt, not in this chat. Then call its describe tool, tell me which accounts you can see, and save the connection so you can use it in future conversations."
    )
}

/// The guide a client's first step refers to, as the link shown under that step: the guide's
/// title and its address.
pub fn guide(client: &str) -> Option<(&'static str, &'static str)> {
    (client == "muse").then_some((
        "Connect Meta Muse",
        "https://mlamoure.github.io/purser/how-to/connect-muse/",
    ))
}

fn pretty(v: &Value) -> String {
    serde_json::to_string_pretty(v).unwrap_or_default()
}

/// The ready-to-paste setup for `client`, with the token and the server's MCP address filled in
/// (the web's `ClientInstructions`). Muse's message goes into a chat, so the token is left out.
pub fn setup(client: &str, mcp_url: &str, token: &str) -> Setup {
    let bearer = format!("Bearer {token}");
    match client {
        "claude-code" => Setup {
            steps: vec![(
                "Run this in a terminal on the machine where you use Claude Code, then start a new session (claude --continue keeps the conversation):".into(),
                Some(format!(
                    "claude mcp add --transport http --scope user purser {mcp_url} --header \"Authorization: {bearer}\""
                )),
            )],
            note: "--scope user makes Purser available in every folder, not only the one the command ran in.".into(),
        },
        "claude-desktop" => {
            let mut args = vec![json!("-y"), json!("mcp-remote"), json!(mcp_url)];
            if needs_allow_http(mcp_url) {
                args.push(json!("--allow-http"));
            }
            args.push(json!("--header"));
            args.push(json!("Authorization:${AUTH_HEADER}"));
            let config = json!({"mcpServers": {"purser": {
                "command": "npx", "args": args, "env": {"AUTH_HEADER": bearer}
            }}});
            Setup {
                steps: vec![(
                    "Claude Desktop reaches a server on your own machine or home network through a small bridge program, which needs Node.js. Open Settings, then Developer, then Edit Config, and put this in claude_desktop_config.json (if the file already has mcpServers, add purser beside the others). Then quit and reopen Claude Desktop.".into(),
                    Some(pretty(&config)),
                )],
                note: "The Connectors dialog in claude.ai and Claude Desktop, and the ChatGPT app, connect from the vendor's servers, so they cannot reach a Purser on your own machine or home network.".into(),
            }
        }
        "codex" => Setup {
            steps: vec![
                (
                    "Codex (OpenAI's agent: the CLI, desktop app and IDE extension share one config). Add this to ~/.codex/config.toml, then restart Codex or open a new thread:".into(),
                    Some(format!(
                        "[mcp_servers.purser]\nurl = \"{mcp_url}\"\nhttp_headers = {{ Authorization = \"{bearer}\" }}"
                    )),
                ),
                (
                    "The file now holds the token, so make it readable only by you:".into(),
                    Some("chmod 600 ~/.codex/config.toml".into()),
                ),
            ],
            note: "To keep the token out of the file, write bearer_token_env_var = \"PURSER_TOKEN\" in place of the http_headers line and set PURSER_TOKEN wherever Codex starts. Check with codex mcp list. The ChatGPT app cannot reach a Purser on your own machine or home network.".into(),
        },
        "gemini" => Setup {
            steps: vec![(
                "Gemini CLI and Gemini Code Assist share their settings. One command:".into(),
                Some(format!(
                    "gemini mcp add --scope user --transport http --header \"Authorization: {bearer}\" purser {mcp_url}"
                )),
            )],
            note: "--scope user makes Purser available in every folder. Gemini CLI loads MCP servers only in folders you have marked as trusted. The consumer Gemini app does not support custom MCP servers.".into(),
        },
        "openclaw" => Setup {
            steps: vec![(
                "OpenClaw: one command on the gateway host:".into(),
                Some(format!(
                    "openclaw mcp add purser --url {mcp_url} --transport streamable-http --header \"Authorization: {bearer}\""
                )),
            )],
            note: "Restart the gateway afterwards so the tools are picked up.".into(),
        },
        "muse" => {
            let https = is_https(mcp_url);
            let address = if https {
                mcp_url
            } else {
                EXAMPLE_TAILNET_MCP_URL
            };
            let mut steps: Vec<(String, Option<String>)> = vec![
                (
                    "Meta Muse runs in Meta's cloud and reaches Purser over your own Tailscale network. First put Purser on that network and let Muse join it.".into(),
                    None,
                ),
                (
                    "Then send Muse this message:".into(),
                    Some(muse_message(address)),
                ),
            ];
            if !https {
                steps.push((
                    format!(
                        "Replace {EXAMPLE_TAILNET_MCP_URL} with the https:// address Tailscale gives Purser, followed by /mcp. Muse cannot use {mcp_url}."
                    ),
                    None,
                ));
            }
            Setup {
                steps,
                note: "Muse asks for the token in a prompt of its own. Paste it there, never into the chat.".into(),
            }
        }
        _ => Setup {
            steps: vec![(
                "Any MCP client that speaks streamable HTTP. The usual config shape:".into(),
                Some(pretty(&json!({"mcpServers": {"purser": {
                    "type": "http", "url": mcp_url, "headers": {"Authorization": bearer}
                }}}))),
            )],
            note: "A client that only speaks stdio can use the bridge shown under Claude Desktop.".into(),
        },
    }
}

const SETUP_ADDRESS: &str = "The address above is the one Purser gives out (PURSER_PUBLIC_URL). If your agent reaches Purser at another address, change the host in the snippet.";

/// Said under a client's setup. Not under Muse's when Purser's address is not https: its message
/// then carries the example address, not the one Purser gives out.
pub fn address_note(client: &str, mcp_url: &str) -> Option<&'static str> {
    (client != "muse" || is_https(mcp_url)).then_some(SETUP_ADDRESS)
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_798_113_600; // 2026-12-24T12:00:00Z

    #[test]
    fn expiry_is_a_choice_of_days_or_never() {
        assert_eq!(expires_at("never", NOW), None);
        assert_eq!(
            expires_at("30", NOW).as_deref(),
            Some("2027-01-23T12:00:00Z")
        );
        assert_eq!(
            expires_at("365", NOW).as_deref(),
            Some("2027-12-24T12:00:00Z")
        );
    }

    #[test]
    fn a_code_that_ran_out_is_expired_not_outstanding() {
        let user = |until: Value, oidc: bool| {
            sign_in(
                &json!({"has_password":true,"has_oidc":oidc,"password_reset_expires_at":until}),
                NOW,
            )
        };
        assert_eq!(user(Value::Null, true), ["Password", "SSO"]);
        assert_eq!(user(json!("2026-12-24T12:00:00Z"), false), ["Code expired"]);
        assert_eq!(
            user(json!("2026-12-24T12:00:01+00:00"), true),
            ["Code not used yet", "SSO"]
        );
        assert_eq!(
            sign_in(&json!({"has_password":false,"has_oidc":false}), NOW),
            ["No sign-in yet"]
        );
    }

    #[test]
    fn a_new_user_gets_a_code_to_hand_over_and_an_sso_user_none() {
        let issued = Issued::from_answer(
            &json!({
                "email":"new@example.com","reset_code":"AAAA-BBBB","expires_at":"2026-12-24T15:00:00Z",
                "reset_url":"https://purser.example.com/reset-password"
            }),
            "new@example.com",
            Why::Added,
        )
        .unwrap();
        assert_eq!(
            issued.title(),
            "One-time code for new@example.com, shown once:"
        );
        assert!(issued.what_happened().starts_with("They have no password"));
        assert!(
            issued
                .what_happened()
                .ends_with("https://purser.example.com/reset-password")
        );
        assert!(issued.how_long(NOW).contains("you never see the password"));
        assert!(
            Issued::from_answer(&json!({"reset_code":null}), "sso@example.com", Why::Added)
                .is_none()
        );
    }

    /// #1711: the web's words, and the previous release (no `disabled_at`, no `api_tokens`).
    #[test]
    fn disabling_and_enabling_say_what_ends_and_what_stays() {
        let kim = json!({"email":"kim@example.com","role":"member","has_password":true,"disabled_at":null,"api_tokens":[]});
        assert_eq!(
            disable_prompt(&kim),
            "Disable kim@example.com? They are signed out everywhere, at once, and cannot sign in until you enable them again. Everything they entered stays.\n\nAn API token an administrator gave them keeps working. The administrator who created it can revoke it in Settings, Agents & API."
        );
        assert_eq!(
            enable_prompt(&kim),
            "Enable kim@example.com? They can sign in again. You get a one-time code to give them, and they choose a new password with it."
        );
        let admin = json!({"email":"ada@example.com","role":"admin","has_password":true,"has_oidc":true,"disabled_at":null,"api_tokens":["my-agent","backup script"]});
        assert_eq!(
            disable_prompt(&admin),
            "Disable ada@example.com? They are signed out everywhere, at once, and cannot sign in until you enable them again. Everything they entered stays.\n\nThese API tokens stop working for good, with the agents and scripts that use them: my-agent, backup script. To keep one running, first create a new token for it under your own account.\n\nWebhooks they set up keep sending. Check them in Settings."
        );
        assert_eq!(
            enable_prompt(&admin),
            "Enable ada@example.com? They can sign in again. You get a one-time code to give them, and they choose a new password with it. Single sign-on works without the code. Their old API tokens stay revoked."
        );
        let sso =
            json!({"email":"sso@example.com","role":"member","has_password":false,"has_oidc":true});
        assert_eq!(
            enable_prompt(&sso),
            "Enable sso@example.com? They can sign in again with single sign-on."
        );
        assert!(can_disable(&kim));
        assert!(!can_disable(&sso), "release 2026.12.9 cannot");
        let mut off = kim.clone();
        off["disabled_at"] = json!("2026-12-24T12:00:00Z");
        assert_eq!(sign_in(&off, NOW), ["Disabled"]);
        assert_eq!(
            sign_in_hint(&off, NOW).as_deref(),
            Some("Disabled on Dec 24, 2026. They cannot sign in.")
        );
        let answer = |oidc: bool| {
            json!({"email":"kim@example.com","has_oidc":oidc,"reset_code":"AAAA-BBBB",
                "expires_at":"2026-12-25T12:00:00Z","reset_url":"https://purser.example.com/reset-password"})
        };
        for (oidc, first) in [
            (
                false,
                "They choose a new password with this code. Give them",
            ),
            (
                true,
                "They choose a new password with this code. Single sign-on works without the code. Give them",
            ),
        ] {
            let issued =
                Issued::from_answer(&answer(oidc), "kim@example.com", Why::Enabled).unwrap();
            assert!(issued.what_happened().starts_with(first));
        }
    }

    #[test]
    fn never_echo_rejected_credential_fields() {
        for status in [400, 403, 409, 422, 429, 500] {
            let error = NetError::Status(status, "private input".into());
            for password in [true, false] {
                assert!(!access_problem(&error, password).contains("private input"));
            }
        }
        let old = NetError::Status(403, r#"{"code":"browser_sign_in_required"}"#.into());
        assert_eq!(access_problem(&old, true), notice::SIGN_IN_AGAIN);
    }

    #[test]
    fn the_forms_say_why_they_cannot_save() {
        assert_eq!(
            password_hint("", "longenough", "longenough"),
            Some("Enter your current password.")
        );
        assert_eq!(
            password_hint("old", "short", "short"),
            Some("The new password needs at least 8 characters.")
        );
        assert_eq!(
            password_hint("old", "longenough", "longenougH"),
            Some("The two new passwords are not the same.")
        );
        assert_eq!(password_hint("old", "longenough", "longenough"), None);
        assert_eq!(token_hint(" ", &["read"]), Some("Enter a token name."));
        assert_eq!(token_hint("agent", &[]), Some("Choose at least one scope."));
        assert_eq!(
            password_changed(2),
            "Password changed. 2 other sign-ins were signed out."
        );
    }

    #[test]
    fn each_client_gets_its_setup_with_the_token_and_address() {
        let url = "https://purser.example.com/mcp";
        for (client, _) in CLIENTS.into_iter().filter(|(c, _)| *c != "muse") {
            let s = setup(client, url, "tok_synthetic");
            let snippets: String = s.steps.iter().filter_map(|(_, s)| s.clone()).collect();
            if client != "codex" || !snippets.is_empty() {
                assert!(snippets.contains("tok_synthetic"), "{client}");
                assert!(snippets.contains(url), "{client}");
            }
        }
        assert!(
            setup("claude-code", url, "t").steps[0]
                .1
                .as_deref()
                .unwrap()
                .starts_with("claude mcp add --transport http --scope user purser https://")
        );
        let desktop = setup("claude-desktop", "http://192.0.2.4:8000/mcp", "t");
        assert!(
            desktop.steps[0]
                .1
                .as_deref()
                .unwrap()
                .contains("--allow-http")
        );
        assert!(!needs_allow_http("http://localhost:8000/mcp"));
    }

    #[test]
    fn meta_muse_is_listed_after_openclaw_and_before_other() {
        let names: Vec<&str> = CLIENTS.iter().map(|(_, name)| *name).collect();
        assert_eq!(names[4..], ["OpenClaw", "Meta Muse", "Other"]);
        assert_eq!(
            guide("muse").map(|(_, url)| url),
            Some("https://mlamoure.github.io/purser/how-to/connect-muse/")
        );
        assert_eq!(guide("openclaw"), None);
    }

    /// Everything Muse's setup shows, and the one text of it that can be copied.
    fn muse(mcp_url: &str) -> (String, String) {
        let s = setup("muse", mcp_url, "tok_synthetic");
        let copied: Vec<String> = s.steps.iter().filter_map(|(_, c)| c.clone()).collect();
        assert_eq!(copied.len(), 1);
        (format!("{s:?}"), copied[0].clone())
    }

    #[test]
    fn muse_gets_a_message_with_an_https_address_and_never_the_token() {
        let url = "https://purser.tailnet.example/mcp";
        let (shown, message) = muse(url);
        // Word for word the web's message: its `ClientInstructions.test.tsx` holds the same text.
        assert_eq!(
            message,
            "Connect to my Purser, the self-hosted personal finance app I run at home. It is on my tailnet and offers an MCP server over streamable HTTP at https://purser.tailnet.example/mcp, signed in with an API token sent as an Authorization: Bearer header. Build a custom connector for it. Ask me for the token through your secure credential prompt, not in this chat. Then call its describe tool, tell me which accounts you can see, and save the connection so you can use it in future conversations."
        );
        assert!(!shown.contains("tok_synthetic"));
        assert!(shown.contains("Paste it there, never into the chat."));
        assert!(!shown.contains("Muse cannot use"));
        assert_eq!(address_note("muse", url), Some(SETUP_ADDRESS));
    }

    #[test]
    fn muse_gets_an_example_address_to_replace_when_pursers_own_is_plain_http() {
        let url = "http://192.0.2.10:8000/mcp";
        let (shown, message) = muse(url);
        assert!(message.contains("at https://purser.example.ts.net/mcp, signed in"));
        assert!(!message.contains(url));
        assert!(!shown.contains("tok_synthetic"));
        assert!(shown.contains(
            "Replace https://purser.example.ts.net/mcp with the https:// address Tailscale gives Purser, followed by /mcp. Muse cannot use http://192.0.2.10:8000/mcp."
        ));
        assert_eq!(address_note("muse", url), None);
        assert_eq!(address_note("claude-code", url), Some(SETUP_ADDRESS));
    }

    #[test]
    fn signing_out_names_the_device_and_whose_it_is() {
        let d = json!({"client_name":"Purser for Linux","device_name":"Laptop","user_email":"kim@example.com"});
        assert_eq!(
            sign_out_prompt(&d, true),
            "Sign out Purser for Linux on Laptop (kim@example.com)? It must sign in again to reach Purser."
        );
        assert!(!sign_out_prompt(&d, false).contains("kim@"));
    }
}
