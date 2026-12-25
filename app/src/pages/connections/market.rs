//! Settings › Market data (review finding I12; the web's `pages/settings/MarketData.tsx`): what
//! the page prices, the providers (stocks and funds, crypto), the benchmarks and the class ETFs
//! as lines with their values and the web's help (Change… opens the side sheet), the price job's
//! last run with Fetch now and its result in words, the prices as a table (symbol, source,
//! price, as of) and each symbol's own settings as a table with a row menu (Edit…, Remove).
//! The providers and Fetch now are an administrator's; a member sees the prices and the
//! symbol settings.

use crate::commands::{
    EditItem, OpenItem, OpenMenu, SelectFirst, SelectLast, SelectNext, SelectPrev,
};
use crate::kit::{
    self,
    controls::{self, Kind as ButtonKind, Tone},
    field::{Choice, Field, Opt},
    menu::{At, Item, Menu},
    notice::{Notice, error_sentence},
    sheet::{Return, Sheet},
    table::{Align, Column, Row, Table, Width},
    values,
};
use crate::nav::Route;
use crate::pages::settings::{self, Line, send, when};
use crate::pages::spending::shared::{Data, Report, on_session_change};
use crate::pages::{Page, ViewState};
use crate::shell::{agent_panel::Anchor, state::AppState};
use crate::ui::{self, PressExt as _};
use gpui::{
    AnyElement, App, Context, Entity, FocusHandle, Focusable, Render, Window, div, prelude::*, rems,
};
use gpui_component::input::{Input, InputState};
use reqwest::Method;
use serde_json::{Value, json};

fn s(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}
/// `text`, or `default` when it is empty.
fn or<'a>(text: &'a str, default: &'a str) -> &'a str {
    if text.is_empty() { default } else { text }
}
/// A provider choice the server left empty is "none".
fn or_none(text: &str) -> &str {
    or(text, "none")
}
fn list(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}

/// The stocks and funds providers, with what each covers (the web's `PROVIDERS`).
const PROVIDERS: [(&str, &str, &str); 3] = [
    ("none", "None", ""),
    (
        "tiingo",
        "Tiingo (end-of-day)",
        "US stocks, ETFs and mutual funds. A free account and API key at tiingo.com. Tiingo's \
         pricing page says its free plan is for your own personal use only.",
    ),
    (
        "eodhd",
        "EODHD (end-of-day)",
        "Exchanges worldwide (e.g. VOD.LSE, SHOP.TO) and US mutual funds. A free key allows 20 \
         requests a day and one year of history; a paid plan lifts both. London prices are in \
         pence. EODHD's terms apply.",
    ),
];
const CRYPTO: [(&str, &str); 2] = [("none", "Off"), ("coinbase", "Coinbase")];
const COINBASE_TERMS: &str = "No key. Coinbase's Market Data Terms apply and allow personal use.";
/// The eight classes of a mix, in the web's order and words.
pub const CLASSES: [(&str, &str); 8] = [
    ("us_stocks", "US stocks"),
    ("international_stocks", "International stocks"),
    ("bonds", "Bonds"),
    ("cash", "Cash"),
    ("real_estate", "Real estate"),
    ("commodities", "Commodities"),
    ("crypto", "Crypto"),
    ("other", "Other"),
];
const PRESETS: [(&str, &str); 5] = [
    ("SPY", "S&P 500"),
    ("VTI", "Total US market"),
    ("VT", "Total world"),
    ("BND", "US bonds"),
    ("QQQ", "Nasdaq-100"),
];
const MAX_BENCHMARKS: usize = 5;
const KINDS: [(&str, &str); 2] = [("security", "Stock or fund"), ("crypto", "Crypto")];

const SCOPE: &str = "Market data prices the holdings of every account that isn't connected \
    through SimpleFIN. SimpleFIN accounts are valued by your bank.";
const STOCKS_HELP: &str = "The provider is asked for the daily closes of your stocks, ETFs and \
    funds. It sees ticker symbols only, never share counts, accounts or values. If it doesn't \
    carry a symbol, the fallback provider is asked.";
const CRYPTO_HELP: &str = "The provider is asked for the daily US dollar price of each coin you \
    hold, by its ticker only. Only symbols typed crypto are sent to it, and never to the stocks \
    and funds provider.";
const BENCHMARKS_HELP: &str = "Investment performance is compared with these, given the same \
    deposits. The first is the default.";
const CLASS_HELP: &str = "Your target mix compares a scope with one fund per asset class, \
    weighted by the scope's target. A class left empty has no fund, so a target that gives it a \
    share cannot be compared.";
const SYMBOLS_HELP: &str = "Use this when a provider spells a ticker differently (EODHD lists \
    Vodafone in London as VOD.LSE), to make a symbol crypto, or to stop Purser asking providers \
    for a symbol none of them carry. Changing a ticker or the type asks the provider again.";

/// Where a price came from, in words.
pub fn source_words(source: &str) -> String {
    match source {
        "tiingo" => "Tiingo".into(),
        "eodhd" => "EODHD".into(),
        "coinbase" => "Coinbase".into(),
        "manual" => "Entered by hand".into(),
        "" => values::MISSING.into(),
        other => values::humanize(other),
    }
}

/// "S&P 500 (SPY)", or the symbol alone.
pub fn benchmark_label(symbol: &str) -> String {
    match PRESETS.iter().find(|(s, _)| *s == symbol) {
        Some((s, name)) => format!("{name} ({s})"),
        None => symbol.to_string(),
    }
}

/// " (HTTP 404, not found)": a failed fetch's status and reason.
fn failure_detail(f: &Value) -> String {
    let parts: Vec<String> = [
        f["status"].as_u64().map(|n| format!("HTTP {n}")),
        f["reason"].as_str().map(str::to_string),
    ]
    .into_iter()
    .flatten()
    .collect();
    if parts.is_empty() {
        String::new()
    } else {
        format!(" ({})", parts.join(", "))
    }
}

/// What Fetch now did, in the web's words (`fetchHeadline` and its failures).
pub fn fetch_words(r: &Value) -> String {
    let reasons: Vec<&str> = [s(&r["skipped"]), s(&r["crypto_skipped"])]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect();
    let reasons = reasons.join("; ");
    let fetched = r["fetched"].as_i64().unwrap_or(0);
    let mut out = if !reasons.is_empty() && fetched == 0 {
        format!("Nothing fetched: {reasons}.")
    } else {
        let head = format!(
            "Fetched {} for {}.",
            values::plural(fetched, "close", "closes"),
            values::plural(r["symbols"].as_i64().unwrap_or(0), "symbol", "symbols")
        );
        if reasons.is_empty() {
            head
        } else {
            format!("{head} Not asked: {reasons}.")
        }
    };
    let failed = list(&r["failed"]);
    if !failed.is_empty() {
        out.push_str(&format!(
            " {} failed: {}.",
            values::plural(failed.len() as i64, "symbol", "symbols"),
            failed
                .iter()
                .map(|f| format!("{}{}", s(&f["symbol"]), failure_detail(f)))
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    out.push_str(&format!(
        " Re-valued {}.",
        values::plural(
            r["accounts_projected"].as_i64().unwrap_or(0),
            "account",
            "accounts"
        )
    ));
    out
}

/// What a provider test said (`POST /prices/test`).
pub fn test_words(t: &Value) -> Result<String, String> {
    if t["ok"] == true {
        let p = s(&t["provider"]);
        Ok(if p == "coinbase" {
            "Connection OK: coinbase answered.".into()
        } else {
            format!("Connection OK: {p} answered with the saved key.")
        })
    } else {
        let status = t["status"]
            .as_u64()
            .map(|n| format!(" (HTTP {n})"))
            .unwrap_or_default();
        Err(format!(
            "Connection test failed: {}{status}.",
            t["reason"].as_str().unwrap_or("failed")
        ))
    }
}

/// The symbol's address under `/prices/symbols/`, or why it is not a ticker.
pub fn symbol_path(symbol: &str) -> Result<String, String> {
    let symbol = symbol.trim();
    if matches!(symbol, "" | "." | "..") || symbol.contains(['/', '\\']) {
        return Err("Enter a valid ticker.".into());
    }
    let encoded = url::form_urlencoded::byte_serialize(symbol.as_bytes())
        .collect::<String>()
        .replace('+', "%20");
    Ok(format!("/prices/symbols/{encoded}"))
}

/// The Coinbase pair asked for a crypto symbol without one of its own.
pub fn default_pair(symbol: &str) -> String {
    let key = symbol.trim().to_uppercase();
    if key.is_empty() || key.contains('-') {
        key
    } else {
        format!("{key}-USD")
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Edit {
    Stocks,
    Crypto,
    Benchmarks,
    Classes,
    /// A symbol's settings: the symbol being edited, or a new one.
    Symbol(Option<String>),
}

const LINES: [Edit; 4] = [Edit::Stocks, Edit::Crypto, Edit::Benchmarks, Edit::Classes];

struct Form {
    edit: Edit,
    inputs: Vec<Entity<InputState>>,
    choices: Vec<Choice>,
    /// A symbol's "Don't fetch prices" and "Also remove the prices already fetched".
    toggles: [bool; 2],
    /// The benchmarks being arranged.
    benchmarks: Vec<String>,
    error: Option<String>,
    tested: Option<String>,
    busy: bool,
}

#[derive(Clone, Debug, PartialEq)]
enum MenuItem {
    Edit,
    Remove,
}

pub struct MarketDataPage {
    state: Entity<AppState>,
    focus: FocusHandle,
    symbols_focus: FocusHandle,
    sheet_focus: FocusHandle,
    back: Return,
    data: Data,
    line: usize,
    symbol: usize,
    form: Option<Form>,
    menu: Option<(String, Menu<MenuItem>)>,
    /// A result in words: (where it belongs, success, words).
    result: Option<(&'static str, bool, String)>,
    fetching: bool,
    anchors: settings::Anchors,
}

/// What Market data keeps for Back and Forward.
struct View(usize, usize);

impl Report for MarketDataPage {
    fn reads(&mut self) -> &mut Data {
        &mut self.data
    }
    fn changed(&mut self, _: &str, _: &mut Context<Self>) {}
}

impl MarketDataPage {
    pub fn new(state: Entity<AppState>, _: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut page = MarketDataPage {
            state: state.clone(),
            focus: cx.focus_handle().tab_stop(true),
            symbols_focus: cx.focus_handle().tab_stop(true),
            sheet_focus: cx.focus_handle(),
            back: Return::default(),
            data: Data::default(),
            line: 0,
            symbol: 0,
            form: None,
            menu: None,
            result: None,
            fetching: false,
            anchors: Default::default(),
        };
        on_session_change(&state, cx, |p: &mut Self| {
            p.data.clear();
            p.form = None;
            p.result = None;
        });
        cx.observe_global::<crate::reads::Reads>(|p, cx| p.watch(cx))
            .detach();
        settings::on_admin(cx, Self::watch_admin);
        page.watch(cx);
        page
    }

    fn watch(&mut self, cx: &mut Context<Self>) {
        self.data.watch("status", "/prices/status", cx);
        self.data.watch("symbols", "/prices/symbols", cx);
        // A new source: every read again.
        self.data.remove("config");
        self.watch_admin(cx);
    }

    /// The administrator's read (the providers).
    fn watch_admin(&mut self, cx: &mut Context<Self>) {
        if settings::is_admin(cx) && !self.data.watches("config") {
            self.data.watch("config", "/config", cx);
        }
    }

    fn admin(&self, cx: &App) -> bool {
        settings::is_admin(cx) || self.data.answered("config")
    }

    fn refresh(cx: &mut App) {
        for path in ["/config", "/prices/status", "/prices/symbols"] {
            crate::reads::refresh(path, cx);
        }
    }

    fn settings_rows(&self) -> &[Value] {
        list(self.data.get("symbols"))
    }

    fn open(&mut self, edit: Edit, window: &mut Window, cx: &mut Context<Self>) {
        if edit != Edit::Symbol(None)
            && !matches!(edit, Edit::Symbol(_))
            && self.data.get("config").is_null()
        {
            return;
        }
        self.back.remember(window, cx);
        self.result = None;
        let v = self.data.get("config")["values"].clone();
        let text = |value: &str, masked: bool, window: &mut Window, cx: &mut Context<Self>| {
            let value = value.to_string();
            cx.new(|cx| {
                let mut i = InputState::new(window, cx).masked(masked);
                i.set_value(value, window, cx);
                i
            })
        };
        let notify = |_: &mut Self, _: String, _: &mut Window, cx: &mut Context<Self>| cx.notify();
        let mut form = Form {
            edit: edit.clone(),
            inputs: vec![],
            choices: vec![],
            toggles: [false, false],
            benchmarks: vec![],
            error: None,
            tested: None,
            busy: false,
        };
        let options = |list: &[(&str, &str, &str)]| -> Vec<Opt> {
            list.iter().map(|(k, l, _)| Opt::new(*k, *l)).collect()
        };
        match &edit {
            Edit::Stocks => {
                form.choices.push(Choice::new(
                    options(&PROVIDERS),
                    or_none(s(&v["price_provider"])),
                    false,
                    window,
                    cx,
                    notify,
                ));
                form.choices.push(Choice::new(
                    options(&PROVIDERS),
                    or_none(s(&v["price_fallback_provider"])),
                    false,
                    window,
                    cx,
                    notify,
                ));
                form.inputs.push(text("", true, window, cx));
                form.inputs.push(text("", true, window, cx));
                let days = v["price_stale_days"]
                    .as_u64()
                    .map(|d| d.to_string())
                    .unwrap_or_default();
                form.inputs.push(text(&days, false, window, cx));
            }
            Edit::Crypto => form.choices.push(Choice::new(
                Opt::list(&CRYPTO),
                or_none(s(&v["price_crypto_provider"])),
                false,
                window,
                cx,
                notify,
            )),
            Edit::Benchmarks => {
                form.benchmarks = list(&v["price_benchmarks"])
                    .iter()
                    .map(|b| s(b).to_string())
                    .collect();
                form.inputs.push(text("", false, window, cx));
            }
            Edit::Classes => {
                for (key, _) in CLASSES {
                    let etf = s(&v["price_class_benchmarks"][key]).to_string();
                    form.inputs.push(text(&etf, false, window, cx));
                }
            }
            Edit::Symbol(symbol) => {
                let row = symbol
                    .as_ref()
                    .and_then(|sym| self.settings_rows().iter().find(|r| s(&r["symbol"]) == sym))
                    .cloned()
                    .unwrap_or(Value::Null);
                form.inputs
                    .push(text(symbol.as_deref().unwrap_or(""), false, window, cx));
                for alias in ["tiingo", "eodhd", "coinbase"] {
                    form.inputs
                        .push(text(s(&row["aliases"][alias]), false, window, cx));
                }
                form.choices.push(Choice::new(
                    Opt::list(&KINDS),
                    if row["kind"] == "crypto" {
                        "crypto"
                    } else {
                        "security"
                    },
                    false,
                    window,
                    cx,
                    notify,
                ));
                form.toggles[0] = row["skip_providers"] == true;
            }
        }
        match (form.choices.first(), form.inputs.first()) {
            (Some(c), _) if !matches!(edit, Edit::Symbol(_)) => c.focus(window, cx),
            (_, Some(i)) => i.update(cx, |i, cx| i.focus(window, cx)),
            _ => window.focus(&self.sheet_focus, cx),
        }
        self.form = Some(form);
        cx.notify();
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.form = None;
        self.back.restore(&self.focus, window, cx);
        cx.notify();
    }

    fn fail(&mut self, e: String, cx: &mut Context<Self>) {
        if let Some(f) = &mut self.form {
            f.error = Some(e);
            f.busy = false;
        }
        cx.notify();
    }

    fn input(&self, i: usize, cx: &App) -> String {
        self.form
            .as_ref()
            .and_then(|f| f.inputs.get(i))
            .map(|e| e.read(cx).value().trim().to_string())
            .unwrap_or_default()
    }

    fn choice(&self, i: usize, cx: &App) -> String {
        self.form
            .as_ref()
            .and_then(|f| f.choices.get(i))
            .and_then(|c| c.value(cx))
            .unwrap_or_default()
    }

    /// The `PUT /config` body of the open form, or what to fix.
    fn config_body(&self, cx: &App) -> Result<Value, String> {
        let Some(form) = &self.form else {
            return Err(String::new());
        };
        let saved_fallback = or_none(s(
            &self.data.get("config")["values"]["price_fallback_provider"],
        ))
        .to_string();
        Ok(match form.edit {
            Edit::Stocks => {
                let provider = self.choice(0, cx);
                let mut fallback = self.choice(1, cx);
                if provider == "none" || fallback == provider {
                    fallback = "none".into();
                }
                let typed = self.input(2, cx);
                let days = typed
                    .parse::<u32>()
                    .ok()
                    .filter(|d| (1..=365).contains(d))
                    .ok_or("Stale after must be a whole number of days, 1 to 365.")?;
                let mut body = json!({"price_provider": provider, "price_stale_days": days});
                if fallback != saved_fallback {
                    body["price_fallback_provider"] = json!(fallback);
                }
                let key = self.input(0, cx);
                if provider != "none" && !key.is_empty() {
                    body["price_api_key"] = json!(key);
                }
                let key = self.input(1, cx);
                if fallback != "none" && !key.is_empty() {
                    body["price_fallback_api_key"] = json!(key);
                }
                body
            }
            Edit::Crypto => json!({"price_crypto_provider": self.choice(0, cx)}),
            Edit::Benchmarks => json!({"price_benchmarks": form.benchmarks}),
            Edit::Classes => {
                let mut map = serde_json::Map::new();
                for (i, (key, _)) in CLASSES.iter().enumerate() {
                    map.insert((*key).into(), json!(self.input(i, cx).to_uppercase()));
                }
                json!({"price_class_benchmarks": map})
            }
            Edit::Symbol(_) => return Err(String::new()),
        })
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(form) = &self.form else { return };
        if form.busy {
            return;
        }
        if let Edit::Symbol(_) = form.edit {
            return self.save_symbol(window, cx);
        }
        let body = match self.config_body(cx) {
            Ok(b) => b,
            Err(e) => return self.fail(e, cx),
        };
        // A new key is tested first: a refused key is never saved (the web's StocksCard).
        let tests: Vec<(String, String, &'static str)> = [
            ("price_provider", "price_api_key", "The key"),
            (
                "price_fallback_provider",
                "price_fallback_api_key",
                "The fallback key",
            ),
        ]
        .into_iter()
        .filter_map(|(p, k, what)| {
            let key = body[k].as_str()?;
            let provider = body[p]
                .as_str()
                .map(str::to_string)
                .unwrap_or_else(|| s(&self.data.get("config")["values"][p]).to_string());
            Some((provider, key.to_string(), what))
        })
        .collect();
        if let Some(f) = &mut self.form {
            f.busy = true;
            f.error = None;
        }
        cx.notify();
        self.test_then_save(tests, body, window, cx);
    }

    fn test_then_save(
        &mut self,
        mut tests: Vec<(String, String, &'static str)>,
        body: Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some((provider, key, what)) = tests.pop() {
            send(
                &self.state,
                Method::POST,
                "/prices/test",
                Some(json!({"provider": provider, "api_key": key})),
                window,
                cx,
                move |p: &mut Self, answer, window, cx| match answer {
                    Ok(t) if t["ok"] == true => p.test_then_save(tests, body, window, cx),
                    Ok(t) => {
                        let why = test_words(&t).err().unwrap_or_default();
                        let why = why.trim_start_matches("Connection test failed: ");
                        p.fail(format!("{what} was not saved: the test failed, {why}"), cx)
                    }
                    Err(e) => p.fail(error_sentence(&e).0, cx),
                },
            );
            return;
        }
        send(
            &self.state,
            Method::PUT,
            "/config",
            Some(body),
            window,
            cx,
            |p: &mut Self, answer, window, cx| match answer {
                Ok(_) => {
                    let line = match p.form.as_ref().map(|f| f.edit.clone()) {
                        Some(Edit::Stocks) => "stocks",
                        Some(Edit::Crypto) => "crypto",
                        Some(Edit::Benchmarks) => "benchmarks",
                        _ => "classes",
                    };
                    p.result = Some((line, true, "Saved.".into()));
                    p.form = None;
                    p.back.restore(&p.focus, window, cx);
                    Self::refresh(cx);
                }
                Err(e) => p.fail(error_sentence(&e).0, cx),
            },
        );
    }

    fn save_symbol(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(form) = &self.form else { return };
        let symbol = self.input(0, cx).to_uppercase();
        let path = match symbol_path(&symbol) {
            Ok(p) => p,
            Err(e) => return self.fail(e, cx),
        };
        let kind = self.choice(0, cx);
        let [skip, drop] = form.toggles;
        let body = json!({
            "skip_providers": skip,
            "kind": kind,
            "aliases": {
                "tiingo": self.input(1, cx),
                "eodhd": self.input(2, cx),
                "coinbase": self.input(3, cx),
            },
        });
        if let Some(f) = &mut self.form {
            f.busy = true;
            f.error = None;
        }
        send(
            &self.state,
            Method::PUT,
            path.clone(),
            Some(body),
            window,
            cx,
            move |p: &mut Self, answer, window, cx| match answer {
                Err(e) => p.fail(error_sentence(&e).0, cx),
                Ok(_) if skip && drop => send(
                    &p.state,
                    Method::DELETE,
                    format!("{path}/provider-closes"),
                    None,
                    window,
                    cx,
                    |p: &mut Self, answer, window, cx| match answer {
                        Ok(d) => {
                            let n = d["dropped"].as_i64().unwrap_or(0);
                            p.done_symbol(
                                format!(
                                    "Removed {n} fetched {} of {}.",
                                    if n == 1 { "price" } else { "prices" },
                                    s(&d["symbol"])
                                ),
                                window,
                                cx,
                            )
                        }
                        Err(e) => {
                            Self::refresh(cx);
                            p.fail(error_sentence(&e).0, cx)
                        }
                    },
                ),
                Ok(_) => p.done_symbol("Saved.".into(), window, cx),
            },
        );
    }

    fn done_symbol(&mut self, words: String, window: &mut Window, cx: &mut Context<Self>) {
        self.result = Some(("symbols", true, words));
        self.form = None;
        self.back.restore(&self.symbols_focus, window, cx);
        Self::refresh(cx);
    }

    fn test(&mut self, provider: String, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(f) = &mut self.form {
            f.tested = None;
            f.error = None;
        }
        send(
            &self.state,
            Method::POST,
            "/prices/test",
            Some(json!({"provider": provider})),
            window,
            cx,
            |p: &mut Self, answer, _, cx| {
                let Some(f) = &mut p.form else { return };
                match answer.map(|t| test_words(&t)) {
                    Ok(Ok(words)) => f.tested = Some(words),
                    Ok(Err(words)) => f.error = Some(words),
                    Err(e) => f.error = Some(error_sentence(&e).0),
                }
                cx.notify();
            },
        );
    }

    fn restore_defaults(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        send(
            &self.state,
            Method::DELETE,
            "/config/price_class_benchmarks",
            None,
            window,
            cx,
            |p: &mut Self, answer, window, cx| match answer {
                Ok(_) => {
                    p.result = Some(("classes", true, "Restored the default class ETFs.".into()));
                    p.form = None;
                    p.back.restore(&p.focus, window, cx);
                    Self::refresh(cx);
                }
                Err(e) => p.fail(error_sentence(&e).0, cx),
            },
        );
    }

    fn fetch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.fetching {
            return;
        }
        self.fetching = true;
        self.result = None;
        cx.notify();
        send(
            &self.state,
            Method::POST,
            "/prices/fetch",
            None,
            window,
            cx,
            |p: &mut Self, answer, _, cx| {
                p.fetching = false;
                p.result = Some(match answer {
                    Ok(r) => ("fetch", true, fetch_words(&r)),
                    Err(e) => ("fetch", false, error_sentence(&e).0),
                });
                Self::refresh(cx);
            },
        );
    }

    fn remove_symbol(&mut self, symbol: String, window: &mut Window, cx: &mut Context<Self>) {
        let Ok(path) = symbol_path(&symbol) else {
            return;
        };
        send(
            &self.state,
            Method::DELETE,
            path,
            None,
            window,
            cx,
            move |p: &mut Self, answer, _, cx| {
                p.result = Some(match answer {
                    Ok(_) => (
                        "symbols",
                        true,
                        format!("Removed the settings of {symbol}."),
                    ),
                    Err(e) => ("symbols", false, error_sentence(&e).0),
                });
                Self::refresh(cx);
            },
        );
    }

    fn open_menu(
        &mut self,
        ix: usize,
        at: Option<At>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(row) = self.settings_rows().get(ix) else {
            return;
        };
        let symbol = s(&row["symbol"]).to_string();
        self.symbol = ix;
        let items = vec![
            Item::new(MenuItem::Edit, "edit", "Edit…").key("e"),
            Item::new(MenuItem::Remove, "remove", "Remove").destructive(),
        ];
        let at =
            at.unwrap_or_else(|| settings::below(&self.anchors, &format!("symbol-{ix}"), window));
        let menu = Menu::open(items, at, window, cx)
            .named("symbol-menu", format!("More actions for {symbol}"));
        self.menu = Some((symbol, menu));
        cx.notify();
    }

    fn choose(&mut self, item: MenuItem, window: &mut Window, cx: &mut Context<Self>) {
        let Some((symbol, menu)) = self.menu.take() else {
            return;
        };
        menu.close(&self.symbols_focus, window, cx);
        match item {
            MenuItem::Edit => self.open(Edit::Symbol(Some(symbol)), window, cx),
            MenuItem::Remove => self.remove_symbol(symbol, window, cx),
        }
    }

    fn close_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((_, m)) = self.menu.take() {
            m.close(&self.symbols_focus, window, cx);
        }
        cx.notify();
    }

    fn result_for(&self, place: &'static str) -> Option<AnyElement> {
        let (at, ok, words) = self.result.as_ref()?;
        (*at == place).then(|| {
            if *ok {
                Notice::success(format!("result-{place}"), words.clone()).into_any_element()
            } else {
                Notice::error(format!("result-{place}"), words.clone()).into_any_element()
            }
        })
    }

    fn lines(&self) -> Vec<Line> {
        let config = self.data.get("config");
        let v = &config["values"];
        let loaded = !v.is_null();
        let words = |text: String| {
            div().child(if loaded {
                text
            } else {
                settings::not_loaded().into()
            })
        };
        let provider = or_none(s(&v["price_provider"]));
        let label = |code: &str| {
            PROVIDERS
                .iter()
                .find(|(k, ..)| *k == code)
                .map_or_else(|| values::humanize(code), |(_, l, _)| (*l).to_string())
        };
        let mut stocks = label(provider);
        if provider != "none" {
            stocks.push_str(if config["price_api_key_set"] == true {
                " · key set"
            } else {
                " · key not set"
            });
            let fallback = or_none(s(&v["price_fallback_provider"]));
            if fallback != "none" {
                stocks.push_str(&format!(" · fallback {}", label(fallback)));
            }
        }
        if let Some(d) = v["price_stale_days"].as_u64() {
            stocks.push_str(&format!(
                " · stale after {}",
                values::plural(d as i64, "day", "days")
            ));
        }
        let crypto = values::choice(
            &CRYPTO,
            v["price_crypto_provider"].as_str().or(Some("none")),
        );
        let benchmarks: Vec<String> = list(&v["price_benchmarks"])
            .iter()
            .enumerate()
            .map(|(i, b)| {
                let l = benchmark_label(s(b));
                if i == 0 { format!("{l} (default)") } else { l }
            })
            .collect();
        let benchmarks = if benchmarks.is_empty() {
            "No benchmark: performance is compared with nothing.".into()
        } else {
            benchmarks.join(", ")
        };
        let classes: Vec<String> = CLASSES
            .iter()
            .map(|(k, l)| match s(&v["price_class_benchmarks"][*k]) {
                "" => format!("{l}: none"),
                etf => format!("{l}: {etf}"),
            })
            .collect();
        vec![
            Line {
                id: "stocks",
                title: "Stocks and funds".into(),
                help: Some(STOCKS_HELP.into()),
                value: words(stocks).into_any_element(),
                notice: self.result_for("stocks"),
                editable: loaded,
            },
            Line {
                id: "crypto",
                title: "Crypto".into(),
                help: Some(CRYPTO_HELP.into()),
                value: words(crypto).into_any_element(),
                notice: self.result_for("crypto"),
                editable: loaded,
            },
            Line {
                id: "benchmarks",
                title: "Benchmarks".into(),
                help: Some(BENCHMARKS_HELP.into()),
                value: words(benchmarks).into_any_element(),
                notice: self.result_for("benchmarks"),
                editable: loaded,
            },
            Line {
                id: "classes",
                title: "Class ETFs".into(),
                help: Some(CLASS_HELP.into()),
                value: words(classes.join(" · ")).into_any_element(),
                notice: self.result_for("classes"),
                editable: loaded,
            },
        ]
    }

    /// The price job: last and next run, the latest price, the last failure, Fetch now.
    fn status(&self, cx: &mut Context<Self>) -> AnyElement {
        let st = self.data.get("status");
        let t = crate::appearance::tokens(cx);
        let secondary = crate::appearance::hsla(t.text_secondary);
        let mut facts = vec![format!(
            "Last run: {}.",
            match s(&st["last_run_at"]) {
                "" => "never".into(),
                ts => when(ts),
            }
        )];
        if !s(&st["next_run_at"]).is_empty() {
            facts.push(format!("Next run: {}.", when(s(&st["next_run_at"]))));
        }
        facts.push(format!(
            "Latest price fetched: {}.",
            match s(&st["last_fetched_at"]) {
                "" => "none yet".into(),
                ts => when(ts),
            }
        ));
        let failure = (!st["last_failure"].is_null()).then(|| {
            let f = &st["last_failure"];
            format!(
                "Last failure: {}{} on {}.",
                or(s(&f["symbol"]), "?"),
                failure_detail(f),
                when(s(&f["at"]))
            )
        });
        let symbols = list(&st["symbols"]);
        let coins: Vec<&str> = symbols
            .iter()
            .filter(|r| r["kind"] == "crypto")
            .map(|r| s(&r["symbol"]))
            .collect();
        let crypto_off =
            (or_none(s(&st["crypto_provider"])) == "none" && !coins.is_empty()).then(|| {
                format!(
                    "Crypto prices are off, so Purser fetches no price for {}. Choose a provider \
                     under Crypto, or enter their prices by hand.",
                    coins.join(", ")
                )
            });
        let classes: Vec<String> = list(&st["class_benchmarks"])
            .iter()
            .map(|r| {
                let class = values::choice(&CLASSES, r["class"].as_str());
                let close = match s(&r["price_as_of"]) {
                    "" => "no close yet".into(),
                    d => format!("latest close {}", values::date(d)),
                };
                let mut line = format!("{class}: {}, {close}", s(&r["symbol"]));
                if r["price_only"] == true {
                    line.push_str(" (price only)");
                }
                if r["in_use"] == true {
                    line.push_str(" · in a target");
                }
                line
            })
            .collect();
        let admin = self.admin(cx);
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(
                        ui::heading("price-job", 2, "Last run")
                            .flex_1()
                            .font_weight(gpui::FontWeight::SEMIBOLD),
                    )
                    .when(admin, |d| {
                        d.child(
                            controls::button(
                                "fetch-now",
                                if self.fetching {
                                    "Fetching…"
                                } else {
                                    "Fetch now"
                                },
                                ButtonKind::Standard,
                            )
                            .on_press(ui::pressed(cx, |p: &mut Self, w, cx| p.fetch(w, cx))),
                        )
                    }),
            )
            .child(div().text_sm().text_color(secondary).child(facts.join(" ")))
            .children(failure.map(|f| {
                div()
                    .text_sm()
                    .text_color(crate::appearance::hsla(t.negative))
                    .child(f)
            }))
            .children(self.result_for("fetch"))
            .children(crypto_off.map(|w| div().text_sm().text_color(secondary).child(w)))
            .when(!classes.is_empty(), |d| {
                d.child(div().text_sm().text_color(secondary).child(format!(
                    "Class ETFs of Your target mix: {}.",
                    classes.join("; ")
                )))
            })
            .into_any_element()
    }

    fn prices(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let symbols = list(&self.data.get("status")["symbols"]);
        let columns = vec![
            Column::new("symbol", "Symbol", Width::Fixed(rems(5.5)), Align::Start),
            Column::fill("source", "Source"),
            Column::amount("price", "Price"),
            Column::date("as-of", "As of"),
        ];
        let rows = symbols
            .iter()
            .enumerate()
            .map(|(ix, r)| {
                let sym = s(&r["symbol"]).to_string();
                let price = match r["close"].as_str() {
                    Some(c) if !c.is_empty() => {
                        values::money(Some(c), or(s(&r["currency"]), "USD"))
                    }
                    _ => "No price".into(),
                };
                let as_of = values::date_opt(r["price_as_of"].as_str());
                let stale = r["stale"] == true;
                Row::item(
                    format!("price-{ix}"),
                    format!(
                        "{sym}, {price}, {as_of}{}",
                        if stale { ", stale" } else { "" }
                    ),
                )
                .cell(div().truncate().child(sym))
                .cell(div().truncate().child(source_words(s(&r["source"]))))
                .cell(price)
                .cell(as_of)
                // A stale price says so at the row's end.
                .when(stale, |row| {
                    row.end(controls::state_pill("Stale", Tone::Warning, cx))
                })
            })
            .collect();
        Table::new("prices", "Prices", columns)
            .rows(rows)
            .end_width(rems(if symbols.iter().any(|r| r["stale"] == true) {
                3.5
            } else {
                0.
            }))
            .empty("Purser prices no symbol today.")
            .render(window, cx)
            .into_any_element()
    }

    fn symbol_table(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let columns = vec![
            Column::new("symbol", "Symbol", Width::Fixed(rems(5.5)), Align::Start),
            Column::words("tiingo", "Tiingo ticker", rems(8.)),
            Column::words("eodhd", "EODHD ticker", rems(8.)),
            Column::words("coinbase", "Coinbase pair", rems(8.)),
            Column::new("fetched", "Fetched", Width::Fixed(rems(5.)), Align::Start),
        ];
        let alias = |r: &Value, k: &str| match s(&r["aliases"][k]) {
            "" => values::MISSING.to_string(),
            a => a.to_string(),
        };
        let rows = self
            .settings_rows()
            .iter()
            .enumerate()
            .map(|(ix, r)| {
                let sym = s(&r["symbol"]).to_string();
                let crypto = r["kind"] == "crypto";
                let pair = if crypto {
                    match s(&r["aliases"]["coinbase"]) {
                        "" => default_pair(&sym),
                        p => p.to_string(),
                    }
                } else {
                    values::MISSING.into()
                };
                let fetched = if r["skip_providers"] == true {
                    "No"
                } else {
                    "Yes"
                };
                let name = sym.clone();
                Row::item(
                    format!("symbol-{ix}"),
                    format!("{sym}{}", if crypto { ", crypto" } else { "" }),
                )
                .cell(
                    div()
                        .flex()
                        .gap_2()
                        .items_center()
                        .child(div().truncate().child(sym.clone()))
                        .when(crypto, |d| {
                            d.child(controls::state_pill("Crypto", Tone::Neutral, cx))
                        }),
                )
                .cell(alias(r, "tiingo"))
                .cell(alias(r, "eodhd"))
                .cell(pair)
                .cell(fetched)
                .end(settings::anchored(
                    &self.anchors,
                    format!("symbol-{ix}"),
                    controls::button(format!("symbol-{ix}-more"), "⋯", ButtonKind::Quiet)
                        .accessibility_label(format!("More actions for {name}"))
                        .on_press(ui::pressed(cx, move |p: &mut Self, w, cx| {
                            w.focus(&p.symbols_focus, cx);
                            p.open_menu(ix, None, w, cx)
                        })),
                ))
                .on_press(std::rc::Rc::new(ui::pressed(
                    cx,
                    move |p: &mut Self, w, cx| {
                        w.focus(&p.symbols_focus, cx);
                        p.symbol = ix;
                        cx.notify();
                    },
                )))
            })
            .collect();
        let n = self.settings_rows().len();
        Table::new("symbol-settings", "Symbol settings", columns)
            .rows(rows)
            .focused((n > 0).then_some(self.symbol.min(n.saturating_sub(1))))
            .track_focus(&self.symbols_focus)
            .end_width(rems(2.5))
            .empty("No symbol has settings of its own.")
            .render(window, cx)
            .on_action(cx.listener(move |p, _: &SelectNext, _, cx| {
                p.symbol = (p.symbol + 1).min(n.saturating_sub(1));
                cx.notify();
            }))
            .on_action(cx.listener(|p, _: &SelectPrev, _, cx| {
                p.symbol = p.symbol.saturating_sub(1);
                cx.notify();
            }))
            .on_action(cx.listener(|p, _: &SelectFirst, _, cx| {
                p.symbol = 0;
                cx.notify();
            }))
            .on_action(cx.listener(move |p, _: &SelectLast, _, cx| {
                p.symbol = n.saturating_sub(1);
                cx.notify();
            }))
            .on_action(cx.listener(|p, _: &OpenItem, w, cx| p.open_menu(p.symbol, None, w, cx)))
            .on_action(cx.listener(|p, _: &OpenMenu, w, cx| p.open_menu(p.symbol, None, w, cx)))
            .on_action(cx.listener(|p, _: &EditItem, w, cx| {
                if let Some(sym) = p
                    .settings_rows()
                    .get(p.symbol)
                    .map(|r| s(&r["symbol"]).to_string())
                {
                    p.open(Edit::Symbol(Some(sym)), w, cx)
                }
            }))
            .on_mouse_down(
                gpui::MouseButton::Right,
                cx.listener(|p, e: &gpui::MouseDownEvent, w, cx| {
                    w.focus(&p.symbols_focus, cx);
                    p.open_menu(p.symbol, Some(At::Pointer(e.position)), w, cx);
                    cx.stop_propagation();
                }),
            )
            .into_any_element()
    }

    fn sheet(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let form = self.form.as_ref()?;
        let input = |i: usize, id: &str, label: &str| {
            kit::field::tag(
                id.to_string(),
                Input::new(&form.inputs[i]).aria_label(label.to_string()),
            )
            .w_full()
        };
        let choice = |i: usize, id: &str, label: &str| {
            kit::field::tag(
                id.to_string(),
                form.choices[i].element(id.to_string(), label, false),
            )
        };
        let help = |words: &str| super::general::help_text(words, cx);
        let config = self.data.get("config");
        let v = &config["values"];
        let mut sheet = match &form.edit {
            Edit::Stocks => {
                let provider = form.choices[0].value(cx).unwrap_or_default();
                let fallback = form.choices[1].value(cx).unwrap_or_default();
                let covers = |code: &str| {
                    PROVIDERS
                        .iter()
                        .find(|(k, ..)| *k == code)
                        .map(|(_, _, h)| *h)
                        .unwrap_or("")
                };
                let key_state = |set: bool| if set { "set" } else { "not set" };
                let saved = or_none(s(&v["price_provider"]));
                let saved_fallback = or_none(s(&v["price_fallback_provider"]));
                let mut sheet = Sheet::new("market-sheet", "Stocks and funds")
                    .child(help(STOCKS_HELP))
                    .child(
                        Field::new("provider-field", "Provider")
                            .help(covers(&provider))
                            .child(choice(0, "provider-choice", "Provider")),
                    );
                if provider != "none" {
                    sheet = sheet.child(
                        Field::new("key-field", format!("API key ({})", key_state(config["price_api_key_set"] == true && provider == saved)))
                            .help("Write-only: enter a new key to replace the saved one. A new key is tested before it is saved.")
                            .child(input(0, "price-key", "API key")),
                    );
                }
                sheet = sheet.child(
                    Field::new("stale-field", "Stale after (days)")
                        .help("For every holding, coins included.")
                        .child(input(2, "price-stale", "Stale after (days)")),
                );
                if provider != "none" {
                    sheet = sheet.child(
                        Field::new("fallback-field", "Fallback provider")
                            .help(if fallback == "none" {
                                ""
                            } else {
                                covers(&fallback)
                            })
                            .child(choice(1, "fallback-choice", "Fallback provider")),
                    );
                    if fallback != "none" && fallback != provider {
                        sheet = sheet.child(
                            Field::new(
                                "fallback-key-field",
                                format!(
                                    "Fallback API key ({})",
                                    key_state(
                                        config["price_fallback_api_key_set"] == true
                                            && fallback == saved_fallback
                                    )
                                ),
                            )
                            .child(input(
                                1,
                                "price-fallback-key",
                                "Fallback API key",
                            )),
                        );
                    }
                }
                let mut tests = div().flex().flex_wrap().gap_2();
                if saved != "none" && config["price_api_key_set"] == true {
                    let p = saved.to_string();
                    tests = tests.child(
                        controls::button("test-provider", "Test connection", ButtonKind::Standard)
                            .on_press(ui::pressed(cx, move |pg: &mut Self, w, cx| {
                                pg.test(p.clone(), w, cx)
                            })),
                    );
                }
                if saved_fallback != "none" && config["price_fallback_api_key_set"] == true {
                    let p = saved_fallback.to_string();
                    tests = tests.child(
                        controls::button("test-fallback", "Test fallback", ButtonKind::Standard)
                            .on_press(ui::pressed(cx, move |pg: &mut Self, w, cx| {
                                pg.test(p.clone(), w, cx)
                            })),
                    );
                }
                sheet.child(tests)
            }
            Edit::Crypto => {
                let chosen = form.choices[0].value(cx).unwrap_or_default();
                let saved = or_none(s(&v["price_crypto_provider"])).to_string();
                let mut sheet = Sheet::new("market-sheet", "Crypto")
                    .child(help(CRYPTO_HELP))
                    .child(
                        Field::new("crypto-field", "Provider")
                            .help(if chosen == "coinbase" {
                                COINBASE_TERMS
                            } else {
                                ""
                            })
                            .child(choice(0, "crypto-choice", "Provider")),
                    );
                if saved != "none" {
                    sheet = sheet.child(
                        controls::button("test-crypto", "Test crypto prices", ButtonKind::Standard)
                            .on_press(ui::pressed(cx, move |pg: &mut Self, w, cx| {
                                pg.test(saved.clone(), w, cx)
                            })),
                    );
                }
                sheet
            }
            Edit::Benchmarks => {
                let mut chosen = div().flex().flex_col().gap_1();
                if form.benchmarks.is_empty() {
                    chosen =
                        chosen.child(help("No benchmark: performance is compared with nothing."));
                }
                for (i, b) in form.benchmarks.iter().enumerate() {
                    let sym = b.clone();
                    let sym2 = b.clone();
                    chosen = chosen.child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(div().flex_1().child(benchmark_label(b)))
                            .child(if i == 0 {
                                controls::state_pill("Default", Tone::Neutral, cx)
                                    .into_any_element()
                            } else {
                                controls::button(
                                    format!("default-{i}"),
                                    "Make default",
                                    ButtonKind::Quiet,
                                )
                                .accessibility_label(format!("Make {b} the default"))
                                .on_press(ui::pressed(cx, move |p: &mut Self, _, cx| {
                                    if let Some(f) = &mut p.form {
                                        f.benchmarks.retain(|x| *x != sym);
                                        f.benchmarks.insert(0, sym.clone());
                                    }
                                    cx.notify();
                                }))
                                .into_any_element()
                            })
                            .child(
                                controls::button(
                                    format!("remove-{i}"),
                                    "Remove",
                                    ButtonKind::Quiet,
                                )
                                .accessibility_label(format!("Remove {b}"))
                                .on_press(ui::pressed(
                                    cx,
                                    move |p: &mut Self, _, cx| {
                                        if let Some(f) = &mut p.form {
                                            f.benchmarks.retain(|x| *x != sym2);
                                        }
                                        cx.notify();
                                    },
                                )),
                            ),
                    );
                }
                let mut presets = div().flex().flex_wrap().gap_2();
                if form.benchmarks.len() < MAX_BENCHMARKS {
                    for (sym, name) in PRESETS
                        .iter()
                        .filter(|(s, _)| !form.benchmarks.iter().any(|b| b == s))
                    {
                        let sym = sym.to_string();
                        presets = presets.child(
                            controls::button(
                                format!("preset-{sym}"),
                                format!("+ {name} ({sym})"),
                                ButtonKind::Standard,
                            )
                            .on_press(ui::pressed(
                                cx,
                                move |p: &mut Self, _, cx| {
                                    if let Some(f) = &mut p.form
                                        && f.benchmarks.len() < MAX_BENCHMARKS
                                    {
                                        f.benchmarks.push(sym.clone());
                                    }
                                    cx.notify();
                                },
                            )),
                        );
                    }
                }
                Sheet::new("market-sheet", "Benchmarks")
                    .child(help(BENCHMARKS_HELP))
                    .child(chosen)
                    .child(presets)
                    .child(
                        Field::new("benchmark-field", "Another symbol")
                            .help("Type a symbol, such as GSPC.INDX, then Add.")
                            .child(input(0, "benchmark-symbol", "Another symbol")),
                    )
                    .child(
                        controls::button("benchmark-add", "Add", ButtonKind::Standard).on_press(
                            ui::pressed(cx, |p: &mut Self, w, cx| {
                                let typed = p.input(0, cx).to_uppercase();
                                if let Some(f) = &mut p.form
                                    && !typed.is_empty()
                                    && !f.benchmarks.contains(&typed)
                                    && f.benchmarks.len() < MAX_BENCHMARKS
                                {
                                    f.benchmarks.push(typed);
                                    f.inputs[0].update(cx, |i, cx| i.set_value("", w, cx));
                                }
                                cx.notify();
                            }),
                        ),
                    )
            }
            Edit::Classes => {
                let mut sheet = Sheet::new("market-sheet", "Class ETFs").child(help(CLASS_HELP));
                for (i, (key, label)) in CLASSES.iter().enumerate() {
                    sheet = sheet.child(
                        Field::new(format!("class-{key}"), *label)
                            .optional()
                            .child(input(i, &format!("class-etf-{key}"), label)),
                    );
                }
                sheet.child(
                    controls::button("restore-classes", "Restore defaults", ButtonKind::Standard)
                        .on_press(ui::pressed(cx, |p: &mut Self, w, cx| {
                            p.restore_defaults(w, cx)
                        })),
                )
            }
            Edit::Symbol(existing) => {
                let crypto = form.choices[0].value(cx).as_deref() == Some("crypto");
                let typed = form.inputs[0].read(cx).value().to_string();
                let [skip, drop] = form.toggles;
                let mut sheet = Sheet::new("market-sheet", "Symbol settings")
                    .child(help(SYMBOLS_HELP))
                    .child(
                        Field::new("sym-field", "Symbol")
                            .help(if existing.is_some() {
                                ""
                            } else {
                                "Such as VOD."
                            })
                            .child(input(0, "sym-symbol", "Symbol")),
                    )
                    .child(Field::new("kind-field", "Type").child(choice(0, "sym-kind", "Type")));
                if crypto {
                    sheet = sheet.child(
                        Field::new("pair-field", "Coinbase pair")
                            .optional()
                            .help(if typed.trim().is_empty() {
                                "A US dollar pair. Left empty, the symbol is asked as its own pair."
                                    .to_string()
                            } else {
                                format!("Left empty, Purser asks for {}.", default_pair(&typed))
                            })
                            .child(input(3, "sym-coinbase", "Coinbase pair")),
                    );
                } else {
                    sheet = sheet
                        .child(
                            Field::new("tiingo-field", "Tiingo ticker")
                                .optional()
                                .help("Its own spelling unless Tiingo spells it differently.")
                                .child(input(1, "sym-tiingo", "Tiingo ticker")),
                        )
                        .child(
                            Field::new("eodhd-field", "EODHD ticker")
                                .optional()
                                .help("Such as VOD.LSE.")
                                .child(input(2, "sym-eodhd", "EODHD ticker")),
                        );
                }
                sheet = sheet.child(
                    Field::new("skip-field", "Prices")
                        .help("You'll enter its prices yourself.")
                        .child(
                            controls::toggle_chip(
                                "sym-skip",
                                "Don't fetch prices for this symbol",
                                skip,
                            )
                            .on_press(ui::pressed(
                                cx,
                                |p: &mut Self, _, cx| {
                                    if let Some(f) = &mut p.form {
                                        f.toggles[0] = !f.toggles[0];
                                        if !f.toggles[0] {
                                            f.toggles[1] = false;
                                        }
                                    }
                                    cx.notify();
                                },
                            )),
                        ),
                );
                if skip {
                    sheet = sheet.child(
                        controls::toggle_chip("sym-drop", "Also remove the prices already fetched for it (the ones you entered stay)", drop)
                            .on_press(ui::pressed(cx, |p: &mut Self, _, cx| {
                                if let Some(f) = &mut p.form {
                                    f.toggles[1] = !f.toggles[1];
                                }
                                cx.notify();
                            })),
                    );
                }
                sheet
            }
        };
        if let Some(t) = &form.tested {
            sheet = sheet.note(Notice::success("market-tested", t.clone()));
        }
        let fields: Vec<FocusHandle> = form
            .inputs
            .iter()
            .map(|i| i.read(cx).focus_handle(cx))
            .collect();
        let save = match form.edit {
            Edit::Symbol(_) => "Save symbol",
            _ => "Save",
        };
        Some(
            sheet
                .context("Market data")
                .focus(&self.sheet_focus)
                .next_on_enter(fields)
                .error(form.error.clone())
                .save(save, true, form.busy)
                .on_save(ui::pressed(cx, |p: &mut Self, w, cx| p.save(w, cx)))
                .on_cancel(ui::pressed(cx, |p: &mut Self, w, cx| p.close(w, cx)))
                .over_page()
                .render(cx)
                .into_any_element(),
        )
    }
}

impl Focusable for MarketDataPage {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Page for MarketDataPage {
    fn route(&self) -> Route {
        Route::Settings {
            section: "market-data".into(),
        }
    }
    fn draws_header(&self) -> bool {
        true
    }
    fn save_view(&self, _: &Window, _: &App) -> Option<ViewState> {
        Some(ViewState::new(View(self.line, self.symbol)))
    }
    fn restore_view(&mut self, view: ViewState, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(View(line, symbol)) = view.take() {
            self.line = line;
            self.symbol = symbol;
            cx.notify();
        }
    }
    fn anchor(&self, _: &Window, _: &App) -> Option<Anchor> {
        Some(Anchor::page(&self.route()))
    }
}

impl Render for MarketDataPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let admin = self.admin(cx);
        let secondary = crate::appearance::hsla(crate::appearance::tokens(cx).text_secondary);
        let errors = [
            ("config", "Could not load the market data settings."),
            ("status", "Could not load the price status."),
            ("symbols", "Could not load the symbol settings."),
        ]
        .iter()
        .filter_map(|(k, words)| {
            let e = self.data.error(k)?;
            Some(Notice::failed(format!("market-error-{k}"), *words, e).into_any_element())
        })
        .collect::<Vec<_>>();
        let lines = admin.then(|| {
            settings::lines(
                "market-lines",
                "Market data providers",
                self.lines(),
                Some(self.line),
                &self.focus,
                settings::with_ix(cx, |p: &mut Self, ix, w, cx| {
                    p.line = ix;
                    p.open(LINES[ix.min(LINES.len() - 1)].clone(), w, cx)
                }),
                settings::with_ix(cx, |p: &mut Self, ix, w, cx| {
                    p.line = ix;
                    w.focus(&p.focus, cx);
                    cx.notify();
                }),
                window,
                cx,
            )
            .on_action(cx.listener(|p, _: &SelectNext, _, cx| {
                p.line = (p.line + 1).min(LINES.len() - 1);
                cx.notify();
            }))
            .on_action(cx.listener(|p, _: &SelectPrev, _, cx| {
                p.line = p.line.saturating_sub(1);
                cx.notify();
            }))
            .on_action(cx.listener(|p, _: &OpenItem, w, cx| p.open(LINES[p.line].clone(), w, cx)))
            .on_action(cx.listener(|p, _: &EditItem, w, cx| p.open(LINES[p.line].clone(), w, cx)))
        });
        let body = kit::layout::reading()
            .child(div().text_sm().text_color(secondary).child(SCOPE))
            .children(errors)
            .children(lines)
            .child(self.status(cx))
            .child(
                ui::heading("prices-heading", 2, "Prices").font_weight(gpui::FontWeight::SEMIBOLD),
            )
            .child(self.prices(window, cx))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(
                        ui::heading("symbols-heading", 2, "Symbol settings")
                            .flex_1()
                            .font_weight(gpui::FontWeight::SEMIBOLD),
                    )
                    .child(
                        controls::button(
                            "add-symbol",
                            "Add symbol settings…",
                            ButtonKind::Standard,
                        )
                        .on_press(ui::pressed(cx, |p: &mut Self, w, cx| {
                            p.open(Edit::Symbol(None), w, cx)
                        })),
                    ),
            )
            .child(div().text_sm().text_color(secondary).child(SYMBOLS_HELP))
            .children(self.result_for("symbols"))
            .child(self.symbol_table(window, cx));
        let menu = self.menu.as_ref().map(|(_, m)| {
            m.render(
                window,
                cx,
                |p: &mut Self, item, w, cx| p.choose(item, w, cx),
                |p, w, cx| p.close_menu(w, cx),
                |p| p.menu.as_mut().map(|(_, m)| m),
            )
        });
        div()
            .id("market-data")
            .relative()
            .size_full()
            .child(
                kit::layout::page("market-page")
                    .child(settings::header("market-data", window))
                    .child(kit::layout::scroll("market-scroll").child(body)),
            )
            .children(self.sheet(cx))
            .children(menu)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fetch_results_in_the_webs_words() {
        assert_eq!(
            fetch_words(
                &json!({"fetched": 3, "symbols": 3, "failed": [], "accounts_projected": 2})
            ),
            "Fetched 3 closes for 3 symbols. Re-valued 2 accounts."
        );
        assert_eq!(
            fetch_words(
                &json!({"fetched": 0, "symbols": 0, "skipped": "no provider", "failed": [],
                                "accounts_projected": 0})
            ),
            "Nothing fetched: no provider. Re-valued 0 accounts."
        );
        assert_eq!(
            fetch_words(
                &json!({"fetched": 1, "symbols": 2, "failed": [{"symbol": "EXCO", "status": 404,
                                "reason": "not found"}], "accounts_projected": 1})
            ),
            "Fetched 1 close for 2 symbols. 1 symbol failed: EXCO (HTTP 404, not found). Re-valued 1 account."
        );
    }

    #[test]
    fn tests_and_sources_in_words() {
        assert_eq!(
            test_words(&json!({"ok": true, "provider": "tiingo"})),
            Ok("Connection OK: tiingo answered with the saved key.".into())
        );
        assert_eq!(
            test_words(&json!({"ok": false, "reason": "the provider refused it", "status": 401})),
            Err("Connection test failed: the provider refused it (HTTP 401).".into())
        );
        assert_eq!(source_words("manual"), "Entered by hand");
        assert_eq!(source_words("eodhd"), "EODHD");
        assert_eq!(benchmark_label("SPY"), "S&P 500 (SPY)");
        assert_eq!(benchmark_label("GSPC.INDX"), "GSPC.INDX");
        assert_eq!(default_pair("btc"), "BTC-USD");
        assert_eq!(default_pair("ETH-EUR"), "ETH-EUR");
    }

    #[test]
    fn a_symbol_is_one_encoded_path_segment() {
        assert_eq!(symbol_path("A+B").unwrap(), "/prices/symbols/A%2BB");
        assert!(symbol_path("../other").is_err());
        assert!(symbol_path(" ").is_err());
    }
}
