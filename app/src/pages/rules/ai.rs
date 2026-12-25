//! Settings › Categories › AI categorization (the web's `pages/settings/AiCategorization.tsx`),
//! an administrator's tab: the provider, the daily limit and the minimum confidence, each a
//! settings line with the web's words (what Purser sends and where, how fast, what is waiting)
//! and Change…, which opens the side sheet; "Saved." after each.
//!
//! AI settings are calls to Purser only. A check never forwards the stored credential to a
//! different provider or base URL.
use super::{Edit, RulesPage};
use crate::kit::{
    controls::{self, Kind as ButtonKind},
    field::{Choice, Field, Opt},
    notice::Notice,
    sheet::Sheet,
};
use crate::pages::connections::general::help_text;
use crate::pages::settings::{self, Line, send};
use crate::pages::spending::shared::{list, txt};
use crate::ui::{self, PressExt as _};
use gpui::{
    AnyElement, App, Context, Entity, FocusHandle, Focusable as _, Window, div, prelude::*,
};
use gpui_component::input::{Input, InputState};
use reqwest::Method;
use serde_json::{Value, json};

const HOSTED: &str = "https://api.openai.com/v1";
const PROVIDERS: [(&str, &str); 4] = [
    ("none", "Off"),
    ("local", "Local model (OpenAI-compatible)"),
    ("openai", "Hosted OpenAI-compatible service"),
    ("anthropic", "Anthropic"),
];
const DAILY_LIMIT_MAX: u32 = 10_000;

const PROVIDER_HELP: &str = "Optional: a model categorizes new transactions that no rule or \
    earlier choice covers. Purser is fully functional with this off. A local model keeps your \
    transactions on your own hardware.";
const LIMIT_HELP: &str = "The most transactions Purser sends to the model in one day, by itself \
    (newest first; the rest are sent on a later day) and when an agent or app asks with an API \
    token. Rules and your earlier choices are not limited, and neither are transactions you send \
    to the AI yourself.";
const CONFIDENCE_HELP: &str = "A guess below this is not applied: the transaction stays \
    uncategorized, so it is flagged for review.";
const OFF_NOTE: &str = " AI categorization is off, so this applies once you choose a provider.";

/// Which of the tab's settings a sheet changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Provider,
    Limit,
    Confidence,
}

impl Part {
    pub fn key(self) -> &'static str {
        match self {
            Part::Provider => "ai-provider",
            Part::Limit => "ai-limit",
            Part::Confidence => "ai-confidence",
        }
    }
}

/// Where the data goes and what that means (the web's `destination`).
pub fn destination(provider: &str) -> (&'static str, &'static str) {
    match provider {
        "local" => (
            "the server at this address",
            "With a model on your own hardware, this stays on your network.",
        ),
        "anthropic" => (
            "Anthropic",
            "This leaves your network, and Anthropic's terms apply.",
        ),
        _ => (
            "the service at this URL",
            "With a hosted service, this leaves your network and that provider's terms apply.",
        ),
    }
}

fn transactions(n: u64) -> String {
    format!(
        "{n} {}",
        if n == 1 {
            "transaction"
        } else {
            "transactions"
        }
    )
}

/// Days the automatic pass needs for `waiting` rows at `limit` a day.
pub fn days_at_limit(waiting: u64, limit: u64) -> Option<u64> {
    (limit > 0).then(|| waiting.div_ceil(limit))
}

/// Where the automatic pass stands today (the web's `LimitStatus`).
pub fn limit_status(status: &Value) -> Vec<String> {
    let waiting = status["waiting"].as_u64().unwrap_or(0);
    let limit = status["daily_limit"].as_u64().unwrap_or(0);
    let mut out = vec![format!(
        "{} of {limit} asked today.",
        status["asked_today"].as_u64().unwrap_or(0)
    )];
    let verb = if waiting == 1 { "is" } else { "are" };
    out.push(if waiting == 0 {
        "No uncategorized transactions are waiting.".into()
    } else {
        match days_at_limit(waiting, limit) {
            None => format!(
                "{} with no category {verb} waiting, and none will be sent while the limit is 0.",
                transactions(waiting)
            ),
            Some(d) => format!(
                "{} with no category {verb} waiting: about {d} {} at this limit.",
                transactions(waiting),
                if d == 1 { "day" } else { "days" }
            ),
        }
    });
    let unplaced = status["unplaced"].as_u64().unwrap_or(0);
    if unplaced > 0 {
        out.push(format!(
            "The model could not place {}. They are not sent again unless you change the model: \
             categorize them yourself, or send one to the AI from its register.",
            transactions(unplaced)
        ));
    }
    out
}

/// Before a provider is saved: how many transactions will leave, and how fast (`WillSend`).
pub fn will_send(provider: &str, to_send: u64, limit: u64) -> String {
    let (to, _) = destination(provider);
    let lead = if to_send == 1 {
        "1 transaction has no category yet. ".to_string()
    } else {
        format!("{to_send} transactions have no category yet. ")
    };
    let rest = match days_at_limit(to_send, limit) {
        None => format!(
            "With this provider saved, Purser would send them to {to}, but the daily limit is 0, so none are sent until you raise it."
        ),
        Some(days) => format!(
            "With this provider saved, Purser sends them to {to}: up to {limit} a day, newest first, starting with the next bank sync{}. To send fewer, lower the daily limit below before you save.",
            if days > 1 {
                format!(" (about {days} days)")
            } else {
                String::new()
            }
        ),
    };
    lead + &rest
}

fn number(text: &str, min: u32, max: u32, what: &str) -> Result<u32, String> {
    text.trim()
        .parse::<u32>()
        .ok()
        .filter(|n| *n >= min && *n <= max)
        .ok_or_else(|| format!("{what} must be a whole number from {min} to {max}."))
}

/// A typed percentage as the stored 0..1 value: 0 to 100 with at most one decimal place.
pub fn confidence(input: &str) -> Result<Value, String> {
    let text = input.trim().trim_end_matches('%').trim();
    let (whole, tenth) = text.split_once('.').unwrap_or((text, ""));
    let ok = !whole.is_empty()
        && whole.len() <= 3
        && whole.chars().all(|c| c.is_ascii_digit())
        && tenth.len() <= 1
        && tenth.chars().all(|c| c.is_ascii_digit())
        && !(text.contains('.') && tenth.is_empty());
    let tenths = ok
        .then(|| whole.parse::<u64>().ok())
        .flatten()
        .map(|w| w * 10 + tenth.parse::<u64>().unwrap_or(0))
        .filter(|t| *t <= 1000)
        .ok_or("Minimum confidence must be a percentage from 0 to 100.")?;
    // A probability, not money: the stored value is a fraction to three places.
    Ok(json!(tenths as f64 / 1000.0))
}

/// A stored confidence (0 to 1) as the percentage people read, to a tenth: "70", "85.5".
pub fn confidence_percent(value: &Value) -> String {
    match value.as_f64() {
        Some(v) => {
            let tenths = (v * 1000.0).round() as i64;
            if tenths % 10 == 0 {
                (tenths / 10).to_string()
            } else {
                format!("{}.{}", tenths / 10, tenths % 10)
            }
        }
        None => String::new(),
    }
}

fn same_destination(provider: &str, url: &str, values: &Value) -> bool {
    provider == txt(values, "ai_provider")
        && (provider == "anthropic"
            || url.trim_end_matches('/') == txt(values, "ai_base_url").trim_end_matches('/'))
}

/// What saving a provider would do with the saved key, said before Save (in place).
pub fn save_prompt(provider: &str, url: &str, keep_key: bool, config: &Value) -> Option<String> {
    let destination = if provider == "anthropic" {
        "Anthropic"
    } else {
        url
    };
    (keep_key && config["ai_api_key_set"] == true && !same_destination(provider, url, &config["values"]))
        .then(|| format!(
            "Saving uses the saved API key at {destination}: it authorizes Purser to send your existing key and uncategorized transactions to the new destination. Enter a new key or clear the saved one first if you do not want that."
        ))
}

/// The open sheet's fields.
pub struct Draft {
    provider: Choice,
    url: Entity<InputState>,
    model: Entity<InputState>,
    key: Entity<InputState>,
    timeout: Entity<InputState>,
    limit: Entity<InputState>,
    confidence: Entity<InputState>,
    part: Part,
}

impl Draft {
    pub fn new(
        part: Part,
        config: &Value,
        window: &mut Window,
        cx: &mut Context<RulesPage>,
    ) -> Self {
        let v = &config["values"];
        let provider = match txt(v, "ai_provider") {
            "" => "none",
            p => p,
        };
        let mut url = txt(v, "ai_base_url").to_string();
        if provider != "openai" && url.trim_end_matches('/') == HOSTED {
            url.clear();
        }
        let text =
            |value: String, masked: bool, window: &mut Window, cx: &mut Context<RulesPage>| {
                cx.new(|cx| {
                    let mut i = InputState::new(window, cx).masked(masked);
                    i.set_value(value, window, cx);
                    i
                })
            };
        Draft {
            provider: Choice::new(
                Opt::list(&PROVIDERS),
                provider,
                false,
                window,
                cx,
                |p: &mut RulesPage, chosen, w, cx| {
                    if let Some(d) = p.form.as_mut().and_then(|f| f.ai.as_mut()) {
                        d.key = cx.new(|cx| InputState::new(w, cx).masked(true));
                        let url = d.url.read(cx).value().to_string();
                        if chosen == "openai" && url.trim().is_empty() {
                            d.url.update(cx, |i, cx| i.set_value(HOSTED, w, cx));
                        }
                        if chosen == "local" && url.trim_end_matches('/') == HOSTED {
                            d.url.update(cx, |i, cx| i.set_value("", w, cx));
                        }
                    }
                    p.check = None;
                    cx.notify();
                },
            ),
            url: text(url, false, window, cx),
            model: text(txt(v, "ai_model").into(), false, window, cx),
            key: text(String::new(), true, window, cx),
            timeout: text(
                v["ai_timeout_seconds"]
                    .as_u64()
                    .map(|n| n.to_string())
                    .unwrap_or_default(),
                false,
                window,
                cx,
            ),
            limit: text(
                v["ai_daily_limit"]
                    .as_u64()
                    .map(|n| n.to_string())
                    .unwrap_or_default(),
                false,
                window,
                cx,
            ),
            confidence: text(
                confidence_percent(&v["ai_min_confidence"]),
                false,
                window,
                cx,
            ),
            part,
        }
    }

    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        match self.part {
            Part::Provider => self.provider.focus(window, cx),
            Part::Limit => self.limit.update(cx, |i, cx| i.focus(window, cx)),
            Part::Confidence => self.confidence.update(cx, |i, cx| i.focus(window, cx)),
        }
    }

    pub fn fields(&self, cx: &App) -> Vec<FocusHandle> {
        match self.part {
            Part::Provider => [&self.url, &self.key, &self.model, &self.timeout]
                .iter()
                .map(|i| i.read(cx).focus_handle(cx))
                .collect(),
            Part::Limit => vec![self.limit.read(cx).focus_handle(cx)],
            Part::Confidence => vec![self.confidence.read(cx).focus_handle(cx)],
        }
    }

    fn provider(&self, cx: &App) -> String {
        self.provider.value(cx).unwrap_or_else(|| "none".into())
    }

    fn text(i: &Entity<InputState>, cx: &App) -> String {
        i.read(cx).value().trim().to_string()
    }

    /// The `PUT /config` body, or what to fix.
    pub fn body(&self, part: Part, config: &Value, cx: &App) -> Result<Value, String> {
        match part {
            Part::Limit => Ok(
                json!({"ai_daily_limit": number(&Self::text(&self.limit, cx), 0, DAILY_LIMIT_MAX, "Daily limit")?}),
            ),
            Part::Confidence => {
                Ok(json!({"ai_min_confidence": confidence(&Self::text(&self.confidence, cx))?}))
            }
            Part::Provider => {
                let provider = self.provider(cx);
                if provider == "none" {
                    return Ok(json!({"ai_provider": "none"}));
                }
                let (url, model, key) = (
                    Self::text(&self.url, cx),
                    Self::text(&self.model, cx),
                    Self::text(&self.key, cx),
                );
                let seconds = number(&Self::text(&self.timeout, cx), 5, 600, "Timeout")?;
                let uses_url = provider != "anthropic";
                if uses_url
                    && ((!url.starts_with("https://") && !url.starts_with("http://"))
                        || (provider == "local" && url.trim_end_matches('/') == HOSTED))
                {
                    return Err(
                        "Enter the provider's base URL. A local model needs its own address."
                            .into(),
                    );
                }
                let _ = config;
                let mut body = json!({"ai_provider": provider, "ai_model": (!model.is_empty()).then_some(model), "ai_timeout_seconds": seconds});
                if uses_url {
                    body["ai_base_url"] = json!(url);
                }
                if !key.is_empty() {
                    body["ai_api_key"] = json!(key);
                }
                Ok(body)
            }
        }
    }

    /// The check request (`models` or `test`): the stored key only at the saved destination.
    fn check_body(&self, config: &Value, cx: &App) -> Result<Value, String> {
        let provider = self.provider(cx);
        let (url, model, key) = (
            Self::text(&self.url, cx),
            Self::text(&self.model, cx),
            Self::text(&self.key, cx),
        );
        let seconds = number(&Self::text(&self.timeout, cx), 5, 600, "Timeout")?;
        let mut body = json!({"provider": provider, "timeout_seconds": seconds,
            "use_stored_key": same_destination(&provider, &url, &config["values"])});
        if provider != "anthropic" {
            body["base_url"] = json!(url);
        }
        if !key.is_empty() {
            body["api_key"] = json!(key);
        }
        if !model.is_empty() {
            body["model"] = json!(model);
        }
        Ok(body)
    }

    pub fn prompt(&self, config: &Value, cx: &App) -> Option<String> {
        let provider = self.provider(cx);
        if provider == "none" {
            return None;
        }
        save_prompt(
            &provider,
            &Self::text(&self.url, cx),
            Self::text(&self.key, cx).is_empty(),
            config,
        )
    }
}

fn check(
    p: &mut RulesPage,
    action: &'static str,
    window: &mut Window,
    cx: &mut Context<RulesPage>,
) {
    let Some(draft) = p.form.as_ref().and_then(|f| f.ai.as_ref()) else {
        return;
    };
    let body = match draft.check_body(p.data.get("config"), cx) {
        Ok(b) => b,
        Err(e) => return p.fail(e, cx),
    };
    p.check = None;
    send(
        &p.state,
        Method::POST,
        format!("/config/ai/{action}"),
        Some(body),
        window,
        cx,
        |p: &mut RulesPage, answer, _, cx| match answer {
            Ok(v) => p.check = Some(v),
            Err(e) => p.fail(crate::kit::notice::error_sentence(&e).0, cx),
        },
    );
}

/// The provider, limit or confidence sheet.
pub fn sheet(
    draft: &Draft,
    part: Part,
    config: &Value,
    status: &Value,
    last: Option<&Value>,
    cx: &mut Context<RulesPage>,
) -> Sheet {
    let input = |i: &Entity<InputState>, id: &str, label: &str| {
        crate::kit::field::tag(id.to_string(), Input::new(i).aria_label(label.to_string())).w_full()
    };
    let off = config["values"]["ai_provider"]
        .as_str()
        .is_none_or(|p| p == "none");
    match part {
        Part::Limit => Sheet::new("rules-sheet", "Daily limit")
            .child(help_text(LIMIT_HELP, cx))
            .child(
                Field::new("ai-limit-field", "Daily limit (transactions a day)")
                    .help(format!(
                        "0 to {DAILY_LIMIT_MAX} (200 by default). 0 sends none. Each transaction is sent once per model, so one the model could not place is not sent again after every sync.{}",
                        if off { OFF_NOTE } else { "" }
                    ))
                    .child(input(&draft.limit, "ai-limit-input", "Daily limit")),
            ),
        Part::Confidence => Sheet::new("rules-sheet", "Minimum confidence")
            .child(help_text(CONFIDENCE_HELP, cx))
            .child(
                Field::new("ai-confidence-field", "Minimum confidence (%)")
                    .help(format!(
                        "0 to 100 (70 by default). A guess that a transaction is a transfer to one of your accounts needs at least 85 whatever this says. Raise it when a small model guesses too freely.{}",
                        if off { OFF_NOTE } else { "" }
                    ))
                    .child(input(&draft.confidence, "ai-confidence-input", "Minimum confidence")),
            ),
        Part::Provider => {
            let provider = draft.provider(cx);
            let mut sheet = Sheet::new("rules-sheet", "AI categorization")
                .child(help_text(PROVIDER_HELP, cx))
                .child(Field::new("ai-provider-field", "Provider").child(crate::kit::field::tag(
                    "ai-provider-choice",
                    draft.provider.element("ai-provider-choice", "Provider", false),
                )));
            if provider == "none" {
                return sheet;
            }
            if provider != "anthropic" {
                sheet = sheet.child(
                    Field::new("ai-url-field", "Base URL")
                        .help(if provider == "local" {
                            "Your server's OpenAI-compatible address, usually ending in /v1. If Purser runs in Docker, localhost is the Purser container: use host.docker.internal or the host's address."
                        } else {
                            "The service's OpenAI-compatible address."
                        })
                        .child(input(&draft.url, "ai-url", "Base URL")),
                );
            }
            let saved_here = same_destination(&provider, &Draft::text(&draft.url, cx), &config["values"]);
            let key_help = match (config["ai_api_key_set"] == true, saved_here) {
                (true, true) => "A key is stored, and Purser sends it to this server. Find models and Test connection send it only to the saved provider and address.",
                (true, false) => "A key is stored, and saving sends it to this server unless you enter another. Find models and Test connection send the stored key only to the saved provider and address, so they check this one without a key.",
                _ if provider == "local" => "Leave empty if your server needs none.",
                _ => "Your provider's key. Purser never shows it again.",
            };
            let mut key = Field::new("ai-key-field", if provider == "local" { "API key (optional)" } else { "API key" })
                .help(key_help)
                .child(input(&draft.key, "ai-key", "API key"));
            if provider == "local" {
                key = key.optional();
            }
            sheet = sheet.child(key);
            if config["ai_api_key_set"] == true {
                sheet = sheet.child(
                    controls::button("clear-ai-key", "Clear the saved key", ButtonKind::Standard).on_press(ui::pressed(cx, |p: &mut RulesPage, w, cx| {
                        send(&p.state, Method::PUT, "/config", Some(json!({"ai_api_key": null})), w, cx, |p: &mut RulesPage, answer, _, cx| {
                            match answer {
                                Ok(_) => p.check = Some(json!({"ok": true, "message": "Key cleared."})),
                                Err(e) => p.fail(crate::kit::notice::error_sentence(&e).0, cx),
                            }
                            RulesPage::refresh(cx);
                        });
                    })),
                );
            }
            sheet = sheet
                .child(Field::new("ai-model-field", "Model").child(input(&draft.model, "ai-model", "Model")))
                .child(
                    Field::new("ai-timeout-field", "Timeout (seconds)")
                        .help("How long to wait for one answer. A model on modest hardware can need 120 or more.")
                        .child(input(&draft.timeout, "ai-timeout", "Timeout")),
                )
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .child(controls::button("ai-models", "Find models", ButtonKind::Standard).on_press(ui::pressed(cx, |p: &mut RulesPage, w, cx| check(p, "models", w, cx))))
                        .child(controls::button("ai-test", "Test connection", ButtonKind::Standard).on_press(ui::pressed(cx, |p: &mut RulesPage, w, cx| check(p, "test", w, cx)))),
                );
            if let Some(c) = last {
                let words = [txt(c, "message"), txt(c, "warning")].into_iter().filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ");
                if !words.is_empty() {
                    sheet = sheet.child(if c["ok"] == false { Notice::error("ai-check", words) } else { Notice::success("ai-check", words) });
                }
                let models: Vec<&str> = list(&c["models"]).iter().filter_map(Value::as_str).collect();
                if !models.is_empty() {
                    let mut row = div().flex().flex_wrap().gap_2();
                    for (i, m) in models.into_iter().enumerate() {
                        let id = m.to_string();
                        row = row.child(controls::button(format!("model-{i}"), m.to_string(), ButtonKind::Quiet).on_press(ui::pressed(cx, move |p: &mut RulesPage, w, cx| {
                            if let Some(d) = p.form.as_ref().and_then(|f| f.ai.as_ref()) {
                                d.model.update(cx, |i, cx| i.set_value(id.clone(), w, cx));
                            }
                            cx.notify();
                        })));
                    }
                    sheet = sheet.child(Field::new("ai-models-found", "Models the provider offers").child(row));
                }
            }
            let (to, after) = destination(&provider);
            let mut sends = div().flex().flex_col().gap_1().child(div().font_weight(gpui::FontWeight::MEDIUM).child("What Purser sends"));
            for d in list(&config["ai_disclosure"]) {
                let items: Vec<&str> = list(&d["sends"]).iter().filter_map(Value::as_str).collect();
                sends = sends.child(help_text(&format!("{}, Purser sends {to}: {}.", txt(d, "when"), items.join(", ")), cx));
            }
            sends = sends.child(help_text(&format!(
                "Each request carries one transaction and nothing else: no balances, no other transactions, and never your bank login. {after}"
            ), cx));
            sheet = sheet.child(sends);
            if let Some(waiting) = status["waiting"].as_u64() {
                let saved = &config["values"];
                let same = provider == txt(saved, "ai_provider") && Draft::text(&draft.model, cx) == txt(saved, "ai_model");
                let to_send = waiting + if same { 0 } else { status["unplaced"].as_u64().unwrap_or(0) };
                if to_send > 0 && !same {
                    let limit = saved["ai_daily_limit"].as_u64().unwrap_or(0);
                    sheet = sheet.child(Notice::warning("ai-will-send", will_send(&provider, to_send, limit)));
                }
            }
            sheet
        }
    }
}

/// The tab: its three lines, or why it cannot show them.
pub fn body(p: &RulesPage, window: &Window, cx: &mut Context<RulesPage>) -> Vec<AnyElement> {
    let config = p.data.get("config");
    if config.is_null() {
        let words = if let Some(e) = p.data.error("config") {
            Notice::failed(
                "ai-load",
                "Could not load the AI categorization settings.",
                e,
            )
        } else if settings::is_admin(cx) {
            Notice::info("ai-load", "Loading the AI categorization settings…")
        } else {
            Notice::info("ai-load", settings::managed_words("AI categorization"))
        };
        return vec![words.into_any_element()];
    }
    let v = &config["values"];
    let provider = match txt(v, "ai_provider") {
        "" => "none",
        p => p,
    };
    let saved = |part: Part| {
        (p.saved == Some(part.key()) && p.form.is_none())
            .then(|| Notice::success(format!("saved-{}", part.key()), "Saved.").into_any_element())
    };
    let provider_words = {
        let label = crate::kit::values::choice(&PROVIDERS, Some(provider));
        if provider == "none" {
            label
        } else {
            let mut parts = vec![label];
            if provider != "anthropic" && !txt(v, "ai_base_url").is_empty() {
                parts.push(txt(v, "ai_base_url").to_string());
            }
            if !txt(v, "ai_model").is_empty() {
                parts.push(format!("model {}", txt(v, "ai_model")));
            }
            parts.push(if config["ai_api_key_set"] == true {
                "key set".into()
            } else {
                "no key".into()
            });
            parts.push(destination(provider).1.to_string());
            parts.join(" · ")
        }
    };
    let status = p.data.get("status");
    let limit = v["ai_daily_limit"].as_u64().unwrap_or(0);
    let mut limit_words = vec![format!("{} a day", transactions(limit))];
    if provider != "none" && !status.is_null() {
        limit_words.extend(limit_status(status));
    }
    let lines = vec![
        Line {
            id: "ai-provider",
            title: "AI categorization".into(),
            help: Some(PROVIDER_HELP.into()),
            value: div().child(provider_words).into_any_element(),
            notice: saved(Part::Provider),
            editable: true,
        },
        Line {
            id: "ai-limit",
            title: "Daily limit".into(),
            help: Some(LIMIT_HELP.into()),
            value: div()
                .flex()
                .flex_col()
                .children(limit_words)
                .into_any_element(),
            notice: saved(Part::Limit),
            editable: true,
        },
        Line {
            id: "ai-confidence",
            title: "Minimum confidence".into(),
            help: Some(CONFIDENCE_HELP.into()),
            value: div()
                .child(format!("{}%", confidence_percent(&v["ai_min_confidence"])))
                .into_any_element(),
            notice: saved(Part::Confidence),
            editable: true,
        },
    ];
    const PARTS: [Part; 3] = [Part::Provider, Part::Limit, Part::Confidence];
    vec![
        settings::lines(
            "ai-lines",
            "AI categorization settings",
            lines,
            Some(p.focused.min(2)),
            &p.focus,
            settings::with_ix(cx, |p: &mut RulesPage, ix, w, cx| {
                p.open(Edit::Ai(PARTS[ix.min(2)]), w, cx)
            }),
            settings::with_ix(cx, |p: &mut RulesPage, ix, w, cx| {
                p.focused = ix;
                w.focus(&p.focus, cx);
                cx.notify();
            }),
            window,
            cx,
        )
        .on_action(cx.listener(|p, _: &crate::commands::SelectNext, _, cx| {
            p.focused = (p.focused + 1).min(2);
            cx.notify();
        }))
        .on_action(cx.listener(|p, _: &crate::commands::SelectPrev, _, cx| {
            p.focused = p.focused.saturating_sub(1);
            cx.notify();
        }))
        .on_action(cx.listener(|p, _: &crate::commands::OpenItem, w, cx| {
            p.open(Edit::Ai(PARTS[p.focused.min(2)]), w, cx)
        }))
        .on_action(cx.listener(|p, _: &crate::commands::EditItem, w, cx| {
            p.open(Edit::Ai(PARTS[p.focused.min(2)]), w, cx)
        }))
        .into_any_element(),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checks_never_reuse_credentials_for_another_address() {
        let saved = json!({"ai_provider":"local","ai_base_url":"https://model.example.com/v1"});
        assert!(same_destination(
            "local",
            "https://model.example.com/v1/",
            &saved
        ));
        assert!(!same_destination(
            "local",
            "https://other.example.com/v1",
            &saved
        ));
        assert!(!same_destination(
            "openai",
            "https://model.example.com/v1",
            &saved
        ));
    }

    #[test]
    fn reuse_says_so_before_saving() {
        let config = json!({"ai_api_key_set":true,"values":{"ai_provider":"local","ai_base_url":"https://first.example/v1"}});
        let prompt = save_prompt("local", "https://second.example/v1", true, &config).unwrap();
        assert!(prompt.contains("https://second.example/v1") && prompt.contains("existing key"));
        assert!(save_prompt("local", "https://second.example/v1", false, &config).is_none());
        assert!(save_prompt("local", "https://first.example/v1", true, &config).is_none());
    }

    #[test]
    fn confidence_as_a_percentage() {
        assert_eq!(confidence("85.5%").unwrap(), json!(0.855));
        assert_eq!(confidence("70").unwrap(), json!(0.7));
        for bad in ["-1", "100.1", "0.01", "inf", "", "5."] {
            assert!(confidence(bad).is_err(), "{bad}");
        }
        assert_eq!(confidence_percent(&json!(0.855)), "85.5");
        assert_eq!(confidence_percent(&json!(0.7)), "70");
    }

    #[test]
    fn pace_and_privacy_in_the_webs_words() {
        assert_eq!(days_at_limit(450, 200), Some(3));
        assert_eq!(days_at_limit(10, 0), None);
        assert_eq!(
            will_send("anthropic", 450, 200),
            "450 transactions have no category yet. With this provider saved, Purser sends them to Anthropic: up to 200 a day, newest first, starting with the next bank sync (about 3 days). To send fewer, lower the daily limit below before you save."
        );
        let status = limit_status(
            &json!({"asked_today": 12, "daily_limit": 200, "waiting": 1, "unplaced": 0}),
        );
        assert_eq!(
            status,
            [
                "12 of 200 asked today.",
                "1 transaction with no category is waiting: about 1 day at this limit."
            ]
        );
        assert_eq!(
            destination("local").1,
            "With a model on your own hardware, this stays on your network."
        );
    }
}
