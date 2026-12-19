//! Versions and the window between the app and its server (DESIGN.md §12; server #1329 §4).
//!
//! The app's version is the server's CalVer, `YYYY.M.PATCH`, and each app release supports the
//! server release of the same version. The server also accepts the previous release's apps: its
//! discovery document (`/.well-known/oauth-authorization-server`, server #1330) carries
//! `purser_version` (its own release) and `purser_oldest_client_version` (the oldest app release
//! it accepts). The server does not enforce the window; the app checks it at connect and refuses a
//! server outside it, saying which side to update.

use std::cmp::Ordering;
use std::fmt;

/// A Purser release, `YYYY.M.PATCH` (for example `2026.12.5`). Ordered by year, month, patch.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct CalVer {
    pub year: u16,
    pub month: u8,
    pub patch: u32,
}

impl CalVer {
    /// Parses `YYYY.M.PATCH`, with or without a leading `v` (release tags are `vYYYY.M.PATCH`).
    /// Refuses anything else: a pre-release suffix, a zero-padded month, a month outside 1–12.
    pub fn parse(s: &str) -> Option<CalVer> {
        let s = s.strip_prefix('v').unwrap_or(s);
        let mut parts = s.split('.');
        let (year, month, patch) = (parts.next()?, parts.next()?, parts.next()?);
        if parts.next().is_some() {
            return None;
        }
        let number = |p: &str| -> Option<u32> {
            let canonical = !p.is_empty()
                && p.bytes().all(|b| b.is_ascii_digit())
                && (p == "0" || !p.starts_with('0'));
            canonical.then(|| p.parse().ok()).flatten()
        };
        let year = u16::try_from(number(year)?).ok()?;
        let month = u8::try_from(number(month)?).ok()?;
        let patch = number(patch)?;
        ((1000..=9999).contains(&year) && (1..=12).contains(&month)).then_some(CalVer {
            year,
            month,
            patch,
        })
    }
}

impl fmt::Display for CalVer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.year, self.month, self.patch)
    }
}

/// This build's version: the workspace version in `Cargo.toml`, which the release bump keeps
/// equal to the server release it supports (`packaging/set-version.py`).
pub fn current() -> CalVer {
    CalVer::parse(env!("CARGO_PKG_VERSION"))
        .expect("the workspace version in Cargo.toml is a CalVer (YYYY.M.PATCH)")
}

/// The outcome of the check at connect.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Window {
    /// The server accepts this app. `newer_app` is set when the server is a release ahead (it
    /// still accepts the previous release's apps): an app update is available but not needed.
    Supported { newer_app: Option<CalVer> },
    /// The server no longer accepts this app: update the app to the server's release.
    UpdateApp { app: CalVer, server: CalVer },
    /// The server is older than this app: update Purser on the server.
    UpdateServer { app: CalVer, server: CalVer },
    /// The server did not say which release it runs (a release before native apps, or not a
    /// Purser server), or said it in a form this app cannot read.
    Unknown {
        app: CalVer,
        reported: Option<String>,
    },
}

impl Window {
    pub fn is_supported(&self) -> bool {
        matches!(self, Window::Supported { .. })
    }

    /// What the app says, in plain words. `None` when there is nothing to say.
    pub fn message(&self) -> Option<String> {
        match self {
            Window::Supported { newer_app: None } => None,
            Window::Supported { newer_app: Some(v) } => {
                Some(format!("An update to Purser for Linux is available ({v})."))
            }
            Window::UpdateApp { app, server } => Some(format!(
                "This server runs Purser {server}, which no longer accepts this app ({app}). \
                 Update Purser for Linux to {server}."
            )),
            Window::UpdateServer { app, server } => Some(format!(
                "This app ({app}) needs Purser {app} on the server, which runs {server}. \
                 Update Purser on the server to {app}."
            )),
            Window::Unknown { app, reported } => Some(match reported {
                None => format!(
                    "This server does not say which Purser release it runs. \
                     Update Purser on the server to {app}."
                ),
                Some(r) => format!(
                    "This server reports a Purser release this app cannot read ({r:?}). \
                     Purser for Linux {app} needs Purser {app} on the server."
                ),
            }),
        }
    }
}

/// Checks the window from the two discovery fields, as the server sent them.
///
/// A server that sends its own release but no oldest accepted release is treated as accepting
/// only its own release.
pub fn check(app: CalVer, purser_version: Option<&str>, oldest_client: Option<&str>) -> Window {
    let Some(reported) = purser_version else {
        return Window::Unknown {
            app,
            reported: None,
        };
    };
    let Some(server) = CalVer::parse(reported) else {
        return Window::Unknown {
            app,
            reported: Some(reported.to_owned()),
        };
    };
    let oldest = match oldest_client {
        None => server,
        Some(o) => match CalVer::parse(o) {
            Some(o) => o,
            None => {
                return Window::Unknown {
                    app,
                    reported: Some(o.to_owned()),
                };
            }
        },
    };
    match app.cmp(&server) {
        Ordering::Greater => Window::UpdateServer { app, server },
        Ordering::Equal => Window::Supported { newer_app: None },
        Ordering::Less if app >= oldest => Window::Supported {
            newer_app: Some(server),
        },
        Ordering::Less => Window::UpdateApp { app, server },
    }
}
