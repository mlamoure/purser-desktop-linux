//! Security (Settings → Administration): how Purser is reached and where agents connect (the
//! web's `pages/settings/Reachability.tsx`), the encryption key, single sign-on, session lifetime
//! and audit retention (`Security.tsx`). Admin controls use Purser's partial config API.
//!
//! A refused save never shows the server's text: validation can echo a rejected write-only OIDC
//! secret.
use crate::{
    appearance::{hsla, tokens},
    auth::{Trust, format_fingerprint},
    commands::Dismiss,
    grant::Grant,
    kit::{
        controls::{self, Kind as ButtonKind, Tone},
        dialog::Confirm,
        field::{Field, segmented, tag},
        layout,
        notice::{self, Notice},
        sheet::{Return, Sheet},
    },
    nav::Route,
    net::NetError,
    pages::{
        Page,
        access::rows::{code, copy, help, section},
    },
    shell::{self, agent_panel::Anchor, state::AppState},
    ui::{self, PressExt as _},
};
use gpui::{
    AnyElement, App, Context, Div, Entity, FocusHandle, Focusable, IntoElement, Render, Role,
    ScrollHandle, SharedString, Stateful, Window, div, prelude::*, rems,
};
use gpui_component::input::{Input, InputContentType, InputState};
use reqwest::Method;
use serde_json::{Value, json};
use std::sync::{Arc, Weak};

const CONFIG: &str = "/config";
const NETWORK: &str = "/config/network";
const SECRET: &str = "oidc_client_secret";
const AUTO: &str = "oidc_auto_provision";
#[derive(Clone, Copy, PartialEq, Eq)]
enum Section {
    Oidc,
    Lifetime,
    Retention,
}
const GROUPS: [Section; 3] = [Section::Oidc, Section::Lifetime, Section::Retention];
impl Section {
    fn title(self) -> &'static str {
        match self {
            Self::Oidc => "Single sign-on (OIDC)",
            Self::Lifetime => "Session lifetime",
            Self::Retention => "Audit retention",
        }
    }
    fn help(self) -> &'static str {
        match self {
            Self::Oidc => {
                "Log in via an OpenID Provider (e.g. Authentik). Enabled once issuer, client ID, and client secret are all set. Logging in with a password keeps working whatever is set here. People who log in only through single sign-on cannot log in while a setting here is wrong or missing."
            }
            Self::Lifetime => {
                "How long a sign-in lasts, for everyone. A browser's lasts the session lifetime; an app's (a native Purser client) lasts until it goes unused for the app lifetime. Each person sees and signs out their own devices under Signed-in devices."
            }
            Self::Retention => {
                "How long the audit log keeps its entries. Reducing it lets the server permanently remove older entries during cleanup."
            }
        }
    }
    fn keys(self) -> &'static [(&'static str, &'static str)] {
        match self {
            Self::Oidc => &[
                ("oidc_issuer", "Issuer URL"),
                ("oidc_client_id", "Client ID"),
                (SECRET, "Client secret"),
                (AUTO, "Unknown users"),
            ],
            Self::Lifetime => &[
                ("session_ttl_days", "Session lifetime (days)"),
                ("session_idle_hours", "Idle timeout (hours)"),
                ("grant_ttl_days", "App lifetime when unused (days)"),
            ],
            Self::Retention => &[("audit_retention_days", "Retain audit entries (days)")],
        }
    }
}
fn bounds(key: &str) -> Option<(u32, u32)> {
    match key {
        "session_ttl_days" => Some((1, 365)),
        "session_idle_hours" => Some((1, 720)),
        "grant_ttl_days" => Some((1, 3650)),
        "audit_retention_days" => Some((7, 3650)),
        _ => None,
    }
}
fn text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        Value::Bool(true) => "Yes".into(),
        Value::Bool(false) => "No".into(),
        _ => String::new(),
    }
}
fn display(v: &Value) -> String {
    let s = text(v);
    if s.is_empty() { "Not set".into() } else { s }
}
// Keep only fields used here. In particular, never prefill a password input.
fn security(config: &Value) -> Value {
    let mut data = json!({"values":{"oidc_enabled":config["values"]["oidc_enabled"]},"overridden":config["overridden"],"encryption":config["encryption"],"secret_set":config["oidc_client_secret_set"]});
    for section in GROUPS {
        for &(key, _) in section.keys() {
            if key != SECRET {
                data["values"][key] = config["values"][key].clone()
            }
        }
    }
    data
}
fn changes(
    section: Section,
    original: &Value,
    auto: bool,
    read: impl Fn(&str) -> String,
) -> Result<Value, String> {
    let mut body = json!({});
    for &(key, label) in section.keys() {
        let raw = read(key);
        let input = raw.trim();
        let value = if let Some((min, max)) = bounds(key) {
            let n = input
                .parse::<u32>()
                .ok()
                .filter(|n| (min..=max).contains(n))
                .ok_or_else(|| format!("{label} must be between {min} and {max}."))?;
            json!(n)
        } else if key == AUTO {
            json!(auto)
        } else if input.is_empty() {
            if key == SECRET {
                continue;
            }
            Value::Null
        } else {
            json!(input)
        };
        if value != original[key] {
            body[key] = value;
        }
    }
    if body == json!({}) {
        return Err("No changes to save.".into());
    }
    Ok(body)
}

// ---- how Purser is reached (the web's `Reachability.tsx`) ----------------------------------------

/// A paragraph of the network guidance: words, the lines to copy (if any), and whether it warns.
#[derive(Debug, PartialEq)]
struct Advice {
    words: String,
    lines: Option<String>,
    warn: bool,
}

fn advice(words: impl Into<String>, warn: bool) -> Advice {
    Advice {
        words: words.into(),
        lines: None,
        warn,
    }
}

fn s<'a>(n: &'a Value, key: &str) -> &'a str {
    n[key].as_str().unwrap_or_default()
}

/// Where Purser can be reached from, in the web's words.
fn mode(n: &Value) -> String {
    match s(n, "reach") {
        "this_machine" => "Reachable from: this machine only.".into(),
        "home_network" => format!("Reachable from: your home network at {}.", s(n, "public_url")),
        "reverse_proxy" => format!(
            "Reachable through: a reverse proxy at {}. Purser serves plain HTTP behind it; the proxy decides who can reach that address.",
            s(n, "public_url")
        ),
        _ => "Reachable from: not reported. This deployment does not tell Purser how its port is published (Docker Compose passes PURSER_BIND_ADDRESS), so this page does not guess.".into(),
    }
}

fn is_loopback(address: &str) -> bool {
    address == "::1" || address.starts_with("127.")
}

/// Everything the web says about the deployment, in its order: the configuration's problems,
/// an address agents cannot use, forwarded headers, and the proxy's checks.
fn guidance(n: &Value) -> Vec<Advice> {
    let mut out = Vec::new();
    let public = s(n, "public_url");
    if n["reach"] == "home_network" {
        out.push(advice("The admin password and agent tokens travel unencrypted (plain HTTP) on the home network, so keep it to a network you trust.", false));
    }
    let allowed: Vec<&str> = n["allowed_hosts"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    if !allowed.is_empty() {
        out.push(advice(
            format!(
                "Also accepted by name: {} (PURSER_ALLOWED_HOSTS).",
                allowed.join(", ")
            ),
            false,
        ));
    }
    if n["reach"] == "home_network" && n["public_url_is_local"] == true {
        out.push(advice(format!("PURSER_PUBLIC_URL still says {public}: agents on other machines are refused until it is this machine's address (or they use a name in PURSER_ALLOWED_HOSTS)."), true));
    } else if n["reach"] == "this_machine" && n["public_url_is_local"] == false {
        out.push(advice(format!("PURSER_PUBLIC_URL is {public}, but Purser's port is published on this machine only: other machines reach that address only through a proxy or tunnel you run on this machine."), true));
    }
    if n["request_host_accepted"] == false {
        let names = if allowed.is_empty() {
            String::new()
        } else {
            format!(", {}", allowed.join(", "))
        };
        let host = s(n, "request_host");
        let bare = if host.starts_with('[') {
            host.split_inclusive(']').next().unwrap_or(host)
        } else {
            host.split(':').next().unwrap_or(host)
        };
        out.push(advice(format!(
            "This app reached Purser at {host}, an address agents cannot use: Purser answers agents only at {public}{names} and localhost on its own machine. Give agents {}, or add {bare} to PURSER_ALLOWED_HOSTS in .env and run docker compose up -d.",
            s(n, "mcp_url")
        ), true));
    }
    if n["forwarded_trusts_everyone"] == true {
        out.push(advice(format!(
            "FORWARDED_ALLOW_IPS={} trusts forwarded headers from every address, so any client can choose the address that the limit on failed sign-ins and wrong setup codes counts and the audit log records. List only the reverse proxy's address. See the reverse proxy guide.",
            s(n, "forwarded_allow_ips")
        ), true));
    }
    if n["reach"] == "reverse_proxy" {
        match s(n, "port_reach") {
            "this_machine" => out.push(advice("Purser's own port is published on this machine only: everything else comes through the proxy.", false)),
            "home_network" => out.push(advice(format!(
                "Purser's own port is also published on the home network (PURSER_BIND_ADDRESS={}), so machines there can reach Purser over plain HTTP without going through the proxy. Unless the proxy runs on another machine, set PURSER_BIND_ADDRESS=127.0.0.1 in .env, then run docker compose up -d.",
                s(n, "bind_address")
            ), true)),
            _ => {}
        }
        if n["via_proxy"] != true {
            out.push(advice(format!("Open Purser in a browser at {public} to have it check that it trusts the proxy's forwarded headers."), false));
        } else if n["forwarded_trusted"] == true {
            out.push(advice(
                "Purser trusts this proxy's forwarded headers: it sees each visitor's own address.",
                false,
            ));
        } else if n["forwarded_trusted"].is_null() {
            out.push(advice("This proxy sends no X-Forwarded-For header, so Purser cannot tell visitors apart: the limit on failed sign-ins counts everyone together. See the reverse proxy guide.", false));
        }
    }
    if n["via_proxy"] == true
        && n["forwarded_trusted"] == false
        && !s(n, "proxy_address").is_empty()
    {
        let proxy = s(n, "proxy_address");
        let why = match n["forwarded_allow_ips"].as_str() {
            Some(c) => format!(
                "FORWARDED_ALLOW_IPS is {c}, which does not include the address this proxy connects from."
            ),
            None => {
                "FORWARDED_ALLOW_IPS is not set, and Purser trusts no proxy until it names one."
                    .into()
            }
        };
        out.push(advice(format!("Purser does not apply this proxy's forwarded headers, so every visitor looks like the proxy ({proxy}): the limit on failed sign-ins counts everyone together, and the audit log records the proxy's address instead of the visitor's. {why}"), true));
        if is_loopback(proxy) {
            out.push(Advice {
                words: "The proxy runs on the same machine as Purser. Earlier versions of Purser trusted a proxy there without being told; this one does not. Set this variable in the environment purser serve starts with, then restart Purser:".into(),
                lines: Some(format!("FORWARDED_ALLOW_IPS={proxy}")),
                warn: false,
            });
            out.push(advice("Any program on this machine can then claim to be any visitor, so only do this where you trust the programs that run on it. See the reverse proxy guide.", false));
        } else {
            out.push(Advice {
                words: "Name the proxy's address in docker-compose.override.yml, then run docker compose up -d:".into(),
                lines: Some(format!("services:\n  purser:\n    environment:\n      FORWARDED_ALLOW_IPS: {proxy}")),
                warn: false,
            });
            out.push(advice("Docker may give the proxy another address when the network is recreated; the reverse proxy guide shows how to pin it.", false));
        }
    }
    out
}

struct Editor {
    section: Section,
    inputs: Vec<(&'static str, &'static str, Entity<InputState>)>,
    auto: bool,
}

pub struct ServerSecurityPage {
    state: Entity<AppState>,
    grant: Weak<Grant>,
    focus: FocusHandle,
    sheet_focus: FocusHandle,
    sheet_return: Return,
    confirm_cancel: FocusHandle,
    scroll: ScrollHandle,
    generation: u64,
    busy: bool,
    loading: bool,
    config: Option<Value>,
    network: Option<Value>,
    editor: Option<Editor>,
    form_error: Option<String>,
    reset: Option<(&'static str, &'static str)>,
    banner: Option<(notice::Kind, String, String)>,
}

fn refusal(e: &NetError) -> String {
    match e {
        NetError::Status(403, _) if !notice::must_sign_in_again(e) => {
            "Only an administrator manages server security.".into()
        }
        NetError::Status(422, _) => {
            "Purser could not accept these settings. Check the values and try again.".into()
        }
        other => notice::error_sentence(other).0,
    }
}

impl ServerSecurityPage {
    pub fn new(state: Entity<AppState>, _: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe(&state, |p, s, cx| {
            let grant = s
                .read(cx)
                .api
                .as_ref()
                .map(Arc::downgrade)
                .unwrap_or_default();
            if !p.grant.ptr_eq(&grant) {
                p.grant = grant;
                p.refresh(cx)
            }
        })
        .detach();
        let grant = state
            .read(cx)
            .api
            .as_ref()
            .map(Arc::downgrade)
            .unwrap_or_default();
        let mut p = Self {
            state,
            grant,
            focus: cx.focus_handle().tab_stop(true),
            sheet_focus: cx.focus_handle(),
            sheet_return: Return::default(),
            confirm_cancel: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            generation: 0,
            busy: false,
            loading: false,
            config: None,
            network: None,
            editor: None,
            form_error: None,
            reset: None,
            banner: None,
        };
        p.refresh(cx);
        p
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        self.generation += 1;
        let generation = self.generation;
        let Some(api) = self.state.read(cx).api.clone() else {
            return;
        };
        self.loading = true;
        cx.notify();
        let rx = crate::net::spawn(async move {
            let config = api.get_json::<Value>(CONFIG).await?;
            let network = api.get_json::<Value>(NETWORK).await;
            Ok::<_, NetError>((security(&config), network))
        });
        cx.spawn(async move |this, cx| {
            let result = rx
                .recv()
                .await
                .unwrap_or_else(|e| Err(NetError::Other(e.to_string())));
            this.update(cx, |p, cx| {
                if generation != p.generation {
                    return;
                }
                p.loading = false;
                match result {
                    Ok((config, network)) => {
                        p.config = Some(config);
                        match network {
                            Ok(n) => p.network = Some(n),
                            Err(e) => {
                                let (words, details) = notice::error_sentence(&e);
                                p.banner = Some((
                                    notice::Kind::Error,
                                    format!("How Purser is reached could not be read. {words}"),
                                    details,
                                ));
                            }
                        }
                    }
                    Err(e) => {
                        p.banner = Some((notice::Kind::Error, refusal(&e), String::new()));
                        p.state.update(cx, |s, cx| s.request_failed(&e, cx));
                    }
                }
                cx.notify()
            })
            .ok();
        })
        .detach();
    }

    /// A write: the changed settings, or removing an override.
    fn write(
        &mut self,
        method: Method,
        path: String,
        body: Option<Value>,
        done: &'static str,
        cx: &mut Context<Self>,
    ) {
        if self.busy {
            return;
        }
        let Some(api) = self.state.read(cx).api.clone() else {
            return;
        };
        self.busy = true;
        self.form_error = None;
        let rx =
            crate::net::spawn(async move { api.send_json(method, &path, body.as_ref()).await });
        cx.spawn(async move |this, cx| {
            let result = rx
                .recv()
                .await
                .unwrap_or_else(|e| Err(NetError::Other(e.to_string())));
            this.update(cx, |p, cx| {
                p.busy = false;
                match result {
                    Ok(value) => {
                        p.editor = None;
                        if value["values"].is_object() {
                            p.config = Some(security(&value));
                        }
                        p.banner = Some((notice::Kind::Success, done.into(), String::new()));
                        crate::reads::refresh(CONFIG, cx);
                        p.refresh(cx);
                    }
                    Err(e) => {
                        if p.editor.is_some() {
                            p.form_error = Some(refusal(&e));
                        } else {
                            p.banner = Some((notice::Kind::Error, refusal(&e), String::new()));
                        }
                        p.state.update(cx, |s, cx| s.request_failed(&e, cx));
                    }
                }
                cx.notify()
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn edit(&mut self, section: Section, w: &mut Window, cx: &mut Context<Self>) {
        let Some(config) = &self.config else { return };
        let mut inputs = vec![];
        for &(key, label) in section.keys() {
            if key == AUTO {
                continue;
            }
            let value = if key == SECRET {
                String::new()
            } else {
                text(&config["values"][key])
            };
            let input = cx.new(|cx| {
                let mut input = InputState::new(w, cx).masked(key == SECRET);
                input.set_value(value, w, cx);
                input
            });
            inputs.push((key, label, input));
        }
        self.sheet_return.remember(w, cx);
        if let Some((_, _, first)) = inputs.first() {
            w.focus(&first.focus_handle(cx), cx);
        }
        self.form_error = None;
        self.editor = Some(Editor {
            section,
            inputs,
            auto: config["values"][AUTO] == true,
        });
        cx.notify();
    }

    fn close_editor(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.editor.take().is_some() {
            self.form_error = None;
            self.sheet_return.restore(&self.focus, w, cx);
            cx.notify();
        }
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        let (Some(editor), Some(config)) = (&self.editor, &self.config) else {
            return;
        };
        let draft = changes(editor.section, &config["values"], editor.auto, |key| {
            editor
                .inputs
                .iter()
                .find(|(k, _, _)| *k == key)
                .map(|(_, _, i)| i.read(cx).value().to_string())
                .unwrap_or_default()
        });
        match draft {
            Ok(body) => self.write(
                Method::PUT,
                CONFIG.into(),
                Some(body),
                "Security settings saved.",
                cx,
            ),
            Err(e) => {
                self.form_error = Some(e);
                cx.notify();
            }
        }
    }
}

impl Focusable for ServerSecurityPage {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Page for ServerSecurityPage {
    fn route(&self) -> Route {
        Route::Settings {
            section: "security/server".into(),
        }
    }
    // No main action: the Settings layout draws the section's header (L102).
    fn draws_header(&self) -> bool {
        false
    }
    fn anchor(&self, _: &Window, _: &App) -> Option<Anchor> {
        Some(Anchor::page(&self.route()))
    }
    fn hints(&self) -> &'static [crate::commands::CommandId] {
        &[]
    }
}

/// A fact as a label and its value, one line each (a single thing's facts, §17.4).
fn fact(label: impl Into<SharedString>, value: impl IntoElement, cx: &App) -> Div {
    div()
        .flex()
        .flex_wrap()
        .gap_x_3()
        .text_sm()
        .child(
            div()
                .w(rems(14.))
                .flex_shrink_0()
                .text_color(hsla(tokens(cx).text_secondary))
                .child(label.into()),
        )
        .child(div().flex_1().min_w(rems(12.)).child(value))
}

/// What the server says is encrypted, in its words, one phrase an item.
fn encrypted_items(enc: &Value) -> Vec<String> {
    enc["encrypted_scopes"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(String::from)
        .collect()
}

/// The value of a fact that is a list: one item a line, in the server's order (L127).
fn item_list(items: Vec<String>) -> Stateful<Div> {
    div()
        .id("encrypted-items")
        .role(Role::List)
        .aria_label("Encrypted in the database")
        .flex()
        .flex_col()
        .gap_1()
        .children(items.into_iter().enumerate().map(|(i, words)| {
            div()
                .id(("encrypted-item", i))
                .role(Role::ListItem)
                .aria_label(words.clone())
                .flex()
                .gap_2()
                .child(div().flex_shrink_0().child("•"))
                .child(div().flex_1().min_w_0().child(words))
        }))
}

impl ServerSecurityPage {
    fn reach(&self, api: &Grant, cx: &mut Context<Self>) -> Div {
        let t = tokens(cx);
        let trust = match &api.server.trust {
            Trust::PurserCa(pin) => format!(
                "Purser's own certificate authority, fingerprint {}",
                format_fingerprint(pin)
            ),
            Trust::System => "This computer's trusted certificate authorities".into(),
        };
        let mut d = div()
            .flex()
            .flex_col()
            .gap_2()
            .child(section("reach-title", "How Purser is reached"))
            .child(fact(
                "This app connects to",
                api.server.base.to_string(),
                cx,
            ))
            .child(fact("It trusts", trust, cx));
        let Some(n) = &self.network else {
            return d.child(help(
                if self.loading {
                    "Loading…"
                } else {
                    "How Purser is reached could not be read."
                },
                cx,
            ));
        };
        d = d.child(div().text_sm().child(mode(n)));
        if let Some(mcp) = n["mcp_url"].as_str() {
            d = d.child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .text_sm()
                    .child("Agents connect at")
                    .child(code("mcp-address", mcp.to_string(), cx))
                    .child(copy(
                        "copy-mcp-address",
                        "Copy",
                        mcp.to_string(),
                        cx,
                        |_, _| {},
                    )),
            );
        }
        for (i, a) in guidance(n).into_iter().enumerate() {
            d = d.child(
                div()
                    .id(SharedString::from(format!("advice-{i}")))
                    .when(a.warn, |d| d.role(Role::Alert))
                    .text_sm()
                    .text_color(hsla(if a.warn { t.warning } else { t.text }))
                    .child(a.words),
            );
            if let Some(lines) = a.lines {
                d = d.child(
                    div()
                        .flex()
                        .items_start()
                        .gap_2()
                        .child(code(&format!("advice-{i}-lines"), lines.clone(), cx).flex_1())
                        .child(copy(
                            format!("copy-advice-{i}"),
                            "Copy",
                            lines,
                            cx,
                            |_, _| {},
                        )),
                );
            }
        }
        let guide = n["guide_url"].as_str().map(String::from);
        let proxy = n["proxy_guide_url"].as_str().map(String::from);
        d.child(
            ui::surface(cx)
                .id("to-change")
                .role(Role::Note)
                .child(
                    div()
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .child("To change this"),
                )
                .child(help(
                    "It is set where Purser is installed, not on this page.",
                    cx,
                ))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_3()
                        .when_some(guide, |d, url| {
                            d.child(ui::on_press(
                                controls::link("guide-reach", "Reach Purser from other machines"),
                                move |_, cx| cx.open_url(&url),
                            ))
                        })
                        .when_some(proxy, |d, url| {
                            d.child(ui::on_press(
                                controls::link("guide-proxy", "Put Purser behind a reverse proxy"),
                                move |_, cx| cx.open_url(&url),
                            ))
                        }),
                ),
        )
    }

    fn encryption(&self, enc: &Value, cx: &mut Context<Self>) -> Div {
        let ok = enc["field_encryption_active"] == true && enc["canary_ok"] == true;
        let mut d = div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(section("encryption-title", "Encryption"))
                    .child(controls::state_pill(if ok { "On" } else { "Check failed" }, if ok { Tone::Positive } else { Tone::Negative }, cx)),
            )
            .child(help(if ok {
                "Payee names, descriptions, memos, schedule names and the audit trail are encrypted inside the database with this instance's key. Amounts, dates and categories stay readable, so reports and dashboards can add them up."
            } else {
                "Purser could not read back its test value with the current key. Check that PURSER_ENCRYPTION_KEY (or its key file) holds the key this database was set up with."
            }, cx));
        let now = crate::agent::time::now();
        d = d.child(fact(
            "Key saved by an administrator",
            match enc["key_acknowledged_at"].as_str() {
                Some(at) => crate::pages::access::words_clock(Some(at), now),
                None => "Not yet".into(),
            },
            cx,
        ));
        if enc["key_acknowledged_at"].is_null() {
            d = d.child(div().flex().child(ui::on_press(
                controls::link("record-key", "Record the key in Setup"),
                |w, cx| {
                    shell::navigate(
                        Route::Settings {
                            section: "setup".into(),
                        },
                        w,
                        cx,
                    )
                },
            )));
        }
        let scopes = encrypted_items(enc);
        d.child(fact(
            "Key fingerprint",
            display(&enc["key_fingerprint"]),
            cx,
        ))
        .child(fact(
            "Self-check",
            if enc["canary_ok"] == true {
                "Passed"
            } else {
                "Failed"
            },
            cx,
        ))
        .when(!scopes.is_empty(), |d| {
            d.child(fact("Encrypted in the database", item_list(scopes), cx))
        })
    }

    fn group(&self, section_: Section, data: &Value, cx: &mut Context<Self>) -> Div {
        let v = &data["values"];
        let mut d = div().flex().flex_col().gap_2();
        let mut title = div().flex().items_center().gap_2().child(section(
            &format!("group-{}", section_.keys()[0].0),
            section_.title(),
        ));
        if section_ == Section::Oidc {
            let on = v["oidc_enabled"] == true;
            title = title.child(controls::state_pill(
                if on { "Enabled" } else { "Disabled" },
                if on { Tone::Positive } else { Tone::Neutral },
                cx,
            ));
        }
        d = d.child(title).child(help(section_.help(), cx));
        if section_ == Section::Oidc
            && let Some(url) = self.network.as_ref().and_then(|n| n["public_url"].as_str())
        {
            d = d.child(fact(
                "Redirect URI",
                format!("{}/auth/oidc/callback", url.trim_end_matches('/')),
                cx,
            ));
        }
        for &(key, label) in section_.keys() {
            let value = match key {
                SECRET => if data["secret_set"] == true {
                    "Set"
                } else {
                    "Not set"
                }
                .to_string(),
                AUTO => if v[key] == true {
                    "Auto-provision as member (verified email only)"
                } else {
                    "Refused — pre-create users here (recommended)"
                }
                .to_string(),
                _ => display(&v[key]),
            };
            let overridden = data["overridden"]
                .as_array()
                .is_some_and(|keys| keys.iter().any(|x| x == key));
            let mut line = div().flex().items_center().gap_2().child(value);
            if overridden {
                line = line.child(tag(
                    format!("reset-{key}"),
                    controls::button(
                        SharedString::from(format!("reset-{key}")),
                        "Restore default…",
                        ButtonKind::Quiet,
                    )
                    .accessibility_label(format!("Restore the default for {label}"))
                    .on_press(ui::pressed(cx, move |p, w, cx| {
                        p.reset = Some((key, label));
                        w.focus(&p.confirm_cancel, cx);
                        cx.notify();
                    })),
                ));
            }
            d = d.child(fact(label, line, cx));
        }
        d.child(
            div().flex().child(tag(
                format!("edit-{}", section_.keys()[0].0),
                controls::button(
                    SharedString::from(format!("edit-{}", section_.keys()[0].0)),
                    "Change…",
                    ButtonKind::Standard,
                )
                .accessibility_label(format!("Change {}", section_.title()))
                .on_press(ui::pressed(cx, move |p, w, cx| p.edit(section_, w, cx))),
            )),
        )
    }

    fn sheet(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let editor = self.editor.as_ref()?;
        let mut sheet = Sheet::new("security-sheet", editor.section.title())
            .focus(&self.sheet_focus)
            .subtitle(editor.section.help())
            .error(self.form_error.clone())
            .save("Save", true, self.busy)
            .next_on_enter(
                editor
                    .inputs
                    .iter()
                    .map(|(_, _, i)| i.focus_handle(cx))
                    .collect::<Vec<_>>(),
            )
            .on_save(ui::pressed(cx, |p, _, cx| p.save(cx)))
            .on_cancel(ui::pressed(cx, |p, w, cx| p.close_editor(w, cx)));
        for (key, label, state) in &editor.inputs {
            let mut input = Input::new(state).aria_label(label.to_string());
            let mut field = Field::new(format!("security-{key}"), *label);
            if *key == SECRET {
                input = input.content_type(InputContentType::NewPassword);
                field = field.help("Leave empty to keep the stored secret.");
            } else if let Some((min, max)) = bounds(key) {
                field = field.help(format!("A whole number from {min} to {max}."));
            } else {
                field = field.optional();
            }
            sheet = sheet.child(field.child(tag(format!("security-{key}-input"), input).w_full()));
        }
        if editor.section == Section::Oidc {
            sheet = sheet.child(
                Field::new("security-unknown", "Unknown users").child(segmented(
                    "security-unknown-choice",
                    "Unknown users",
                    &[
                        ("deny", "Refused (recommended)"),
                        ("auto", "Auto-provision as member"),
                    ],
                    if editor.auto { "auto" } else { "deny" },
                    cx,
                    |p: &mut Self, key, _, cx| {
                        if let Some(e) = &mut p.editor {
                            e.auto = key == "auto";
                        }
                        cx.notify();
                    },
                )),
            );
            sheet = sheet.note(help("Refused: pre-create users here. Auto-provision: a verified email that signs in through SSO becomes a member.", cx));
        }
        Some(sheet.over_page().render(cx).into_any_element())
    }
}

impl Render for ServerSecurityPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut body = div()
            .id("security-body")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .pt_3()
            .child(
                layout::reading()
                    .flex()
                    .flex_col()
                    .when(self.banner.is_some(), |d| d.pb_5())
                    .children(self.banner.as_ref().map(|(kind, words, details)| {
                        Notice::new("security-notice", *kind, words.clone())
                            .details(details.clone())
                            .dismissible({
                                let this = cx.entity().downgrade();
                                move |_, cx| {
                                    this.update(cx, |p, cx| {
                                        p.banner = None;
                                        cx.notify();
                                    })
                                    .ok();
                                }
                            })
                    })),
            );
        let mut col = layout::reading().flex().flex_col().gap_6();
        match self.state.read(cx).api.clone() {
            None => col = col.child(help("Sign in to see server security.", cx)),
            Some(api) => {
                col = col.child(self.reach(&api, cx));
                if let Some(data) = self.config.clone() {
                    col = col.child(self.encryption(&data["encryption"], cx));
                    for group in GROUPS {
                        col = col.child(self.group(group, &data, cx));
                    }
                } else if self.loading {
                    col = col.child(help("Loading…", cx));
                }
            }
        }
        body = body.child(col);
        let confirm = self.reset.map(|(key, label)| {
            Confirm::new("security-confirm", format!("Restore the default for {label}? This removes the saved setting for everyone; the deployment's own value applies again."))
                .action("Restore default", false)
                .cancel_focus(&self.confirm_cancel)
                .on_answer(cx, move |p, yes, w, cx| {
                    p.reset = None;
                    w.focus(&p.focus, cx);
                    if yes {
                        p.write(Method::DELETE, format!("/config/{key}"), None, "Default restored.", cx);
                    }
                    cx.notify();
                })
                .render(cx)
        });
        let sheet = self.sheet(cx);
        div()
            .id("server-security")
            .role(Role::Main)
            .aria_label("Security")
            .track_focus(&self.focus)
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .p_4()
            .on_action(cx.listener(|p, _: &Dismiss, w, cx| {
                if p.editor.is_some() {
                    p.close_editor(w, cx)
                } else {
                    cx.propagate()
                }
            }))
            .child(body)
            .children(sheet)
            .children(confirm)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn no_secret_prefill_or_empty_replacement() {
        let filtered = security(
            &json!({"values":{"oidc_client_secret":"synthetic","oidc_issuer":"old","oidc_auto_provision":false,"unrelated":"private"}}),
        );
        assert!(filtered["values"].get(SECRET).is_none());
        assert!(filtered["values"].get("unrelated").is_none());
        let delta = changes(Section::Oidc, &filtered["values"], false, |_| String::new()).unwrap();
        assert_eq!(delta, json!({"oidc_issuer":null}));
    }
    #[test]
    fn what_is_encrypted_is_one_item_a_phrase() {
        let enc = json!({"encrypted_scopes":["payee names","rules' text, payees and notes"]});
        assert_eq!(
            encrypted_items(&enc),
            ["payee names", "rules' text, payees and notes"]
        );
        assert!(encrypted_items(&json!({})).is_empty());
    }
    #[test]
    fn isolated_secret_replacement_and_provisioning() {
        let delta = changes(
            Section::Oidc,
            &json!({"oidc_auto_provision":false}),
            true,
            |key| {
                if key == SECRET {
                    "new value".into()
                } else {
                    String::new()
                }
            },
        )
        .unwrap();
        assert_eq!(
            delta,
            json!({"oidc_client_secret":"new value","oidc_auto_provision":true})
        );
    }
    #[test]
    fn a_proxy_that_is_not_trusted_gets_its_lines_to_copy() {
        let n = json!({"reach":"reverse_proxy","public_url":"https://purser.example.com","via_proxy":true,
            "forwarded_trusted":false,"proxy_address":"172.18.0.5","port_reach":"this_machine","request_host_accepted":true});
        let all = guidance(&n);
        assert!(all.iter().any(|a| {
            a.warn
                && a.words
                    .contains("every visitor looks like the proxy (172.18.0.5)")
        }));
        let lines = all.iter().find_map(|a| a.lines.clone()).unwrap();
        assert!(lines.ends_with("FORWARDED_ALLOW_IPS: 172.18.0.5"));
        assert_eq!(
            mode(&json!({"reach":"this_machine"})),
            "Reachable from: this machine only."
        );
        let local = json!({"reach":"home_network","public_url":"http://localhost:8000","public_url_is_local":true});
        assert!(
            guidance(&local)
                .iter()
                .any(|a| a.warn && a.words.starts_with("PURSER_PUBLIC_URL still says"))
        );
    }
    #[test]
    fn retention_and_session_limits_match_the_server() {
        for section in [Section::Lifetime, Section::Retention] {
            for &(key, _) in section.keys() {
                let (low, high) = bounds(key).unwrap();
                for n in [low - 1, low, high, high + 1] {
                    let result = changes(section, &Value::Null, false, |k| {
                        if k == key { n.to_string() } else { "7".into() }
                    });
                    assert_eq!(result.is_ok(), (low..=high).contains(&n));
                }
            }
        }
    }
}
