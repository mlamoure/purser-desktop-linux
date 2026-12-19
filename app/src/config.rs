//! Start-up configuration.
//!
//! A person starts the app with no arguments, or the desktop starts it with a `purser://connect`
//! link (the `x-scheme-handler/purser` handler, `Exec=… %u`): `main.rs` puts that link in
//! [`Config::link`]. The paired server lives in `$XDG_CONFIG_HOME/purser-desktop/server.toml`
//! ([`crate::pairing`]) and the sign-in in the keyring ([`crate::secrets`]).
//!
//! Development hooks (environment variables; the desktop suite sets them, a person never needs
//! them):
//!
//! - `PURSER_START`: the first page: `overview` (default), `needs-attention`, `bills`,
//!   `accounts`, or `account:<name>`.
//! - `PURSER_SYNTHETIC=1`: run without a server, on synthetic accounts (with a hidden and a
//!   closed one, both investment groups) and one synthetic connection for Sync now.
//!   `PURSER_SYNTHETIC_ROWS`: how many synthetic register rows (default 50,000).
//! - `PURSER_SYNTHETIC_AGENT=1`: with synthetic data, a scripted agent is connected and answers
//!   each request a moment after it is sent (the in-memory `agent::fake` server).
//! - `PURSER_BENCH`: write the register's scroll frame timing (JSON) to this path;
//!   `PURSER_EXIT_AFTER_BENCH=1` then quits.
//! - `PURSER_REPORT`: append the app's events (JSON lines) to this path ([`crate::report`]).

use crate::nav::Route;
use std::path::PathBuf;

#[derive(Clone, Debug, Default)]
pub struct Config {
    /// A `purser://connect` link (or an address) the app was opened with.
    pub link: Option<String>,
    /// Links that arrive while the app runs (a second start, [`crate::instance`]).
    pub links: Option<async_channel::Receiver<String>>,
    /// Where the paired server is kept; `None` keeps nothing between runs (the in-process
    /// tests). [`Config::from_env`] sets [`crate::pairing::default_dir`].
    pub config_dir: Option<PathBuf>,
    /// Keep the sign-in in memory instead of the keyring (the in-process tests).
    pub memory_secrets: bool,
    pub start: Option<StartPage>,
    pub synthetic: bool,
    pub synthetic_rows: usize,
    pub synthetic_agent: bool,
    pub bench: Option<PathBuf>,
    pub exit_after_bench: bool,
    pub report: Option<PathBuf>,
    /// Watch the desktop's theme (Omarchy files, the Settings portal). Off in the in-process
    /// tests, which have no desktop.
    pub watch_desktop: bool,
}

/// The first page, before the accounts are known (an account is named, not identified).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StartPage {
    Route(Route),
    AccountNamed(String),
}

impl StartPage {
    pub fn parse(s: &str) -> Option<Self> {
        let s = s.trim();
        if let Some(name) = s.strip_prefix("account:") {
            return Some(StartPage::AccountNamed(name.to_string()));
        }
        Route::parse_static(s).map(StartPage::Route)
    }
}

impl Config {
    pub fn from_env() -> Self {
        let var = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
        let rows = var("PURSER_SYNTHETIC_ROWS").and_then(|n| n.parse().ok());
        Config {
            link: None,
            links: None,
            config_dir: crate::pairing::default_dir(),
            memory_secrets: false,
            start: var("PURSER_START").and_then(|s| StartPage::parse(&s)),
            synthetic: var("PURSER_SYNTHETIC").as_deref() == Some("1") || rows.is_some(),
            synthetic_rows: rows.unwrap_or(50_000),
            synthetic_agent: var("PURSER_SYNTHETIC_AGENT").as_deref() == Some("1"),
            bench: var("PURSER_BENCH").map(PathBuf::from),
            exit_after_bench: var("PURSER_EXIT_AFTER_BENCH").as_deref() == Some("1"),
            report: var("PURSER_REPORT").map(PathBuf::from),
            watch_desktop: true,
        }
    }
}
