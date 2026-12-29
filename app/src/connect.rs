//! The Connect screen's steps and words (DESIGN.md §3), with no UI: the shell's
//! `connect_screen` draws them and `shell::state` moves between them.
//!
//! ```text
//!  Link ──paste/open link──▶ Checking ──Purser CA──▶ Confirm ──Trust──▶ SignIn ──▶ Waiting ──▶ (signed in)
//!    ▲                          │ system trust ─────────────────────────▲   ▲          │
//!    └──── error ◀──────────────┘                                        │   └─ error ◀─┘
//!  (start, paired) ──stored sign-in──▶ Resuming ──▶ (signed in) │ revoked ─┘ │ unreachable ─▶ Offline
//!  any request ──pin refused──▶ IdentityChanged ──Re-pair──▶ Link
//! ```

use crate::auth::{ConnectLink, Trust, format_fingerprint, host_line};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    /// Paste a connection link or an address (no server yet).
    Link { error: Option<String> },
    /// Reading the server's discovery document for this link.
    Checking { link: ConnectLink },
    /// Purser's own CA: show the address and the fingerprint and ask before pinning
    /// (trust on first use over the home network, server PR #1350 review).
    Confirm {
        link: ConnectLink,
        server_version: Option<String>,
        /// The server this replaces (one server per install in the beta).
        replaces: Option<String>,
    },
    /// Opening the keyring (it may ask the person to unlock it).
    OpeningKeyring,
    /// A paired server and a stored sign-in: refreshing it.
    Resuming,
    /// A paired server, not signed in: the device name and "Sign in with your browser".
    SignIn {
        notice: Option<String>,
        error: Option<String>,
    },
    /// The browser is open; waiting for the redirect.
    Waiting,
    /// The server did not answer while resuming a stored sign-in.
    Offline { error: String },
    /// The pinned CA was not in the server's chain.
    IdentityChanged {
        pinned: [u8; 32],
        presented: Option<[u8; 32]>,
    },
    /// Signed in (or synthetic data): no Connect screen.
    Done,
}

impl Step {
    /// The name the app's report and the suite use.
    pub fn kind(&self) -> &'static str {
        match self {
            Step::Link { .. } => "link",
            Step::Checking { .. } => "checking",
            Step::Confirm { .. } => "confirm",
            Step::OpeningKeyring => "opening_keyring",
            Step::Resuming => "resuming",
            Step::SignIn { .. } => "sign_in",
            Step::Waiting => "waiting",
            Step::Offline { .. } => "offline",
            Step::IdentityChanged { .. } => "identity_changed",
            Step::Done => "done",
        }
    }

    pub fn shows_screen(&self) -> bool {
        *self != Step::Done
    }
}

pub const TITLE: &str = "Connect to your Purser";

pub const LINK_HELP: &str = "In Purser on the web, open Settings → Agents & API → Signed-in devices → Connect a \
device, then open the link on this computer or paste it here. A server with a publicly trusted \
certificate can also be reached by its https:// address.";

/// The first screen's second paragraph: a new server has no administrator yet, so no one can
/// open Settings there; the command prints the link (review finding C1).
pub const NEW_SERVER_HELP: &str = "Setting up a new Purser? Run purser admin connect-link on the \
machine Purser runs on: it prints the link for this computer.";

/// A `purser://connect` link found on the clipboard, offered on the first screen.
pub fn clipboard_link(text: &str) -> Option<String> {
    let text = text.trim();
    (text.starts_with("purser://connect") && ConnectLink::parse(text).is_ok())
        .then(|| text.to_string())
}

pub fn clipboard_words(link: &str) -> String {
    match ConnectLink::parse(link) {
        Ok(l) => format!(
            "A connection link for {} is on the clipboard.",
            l.host_line()
        ),
        Err(_) => "A connection link is on the clipboard.".into(),
    }
}

/// While the browser sign-in is pending.
pub const WAITING_HELP: &str = "No browser window? Open it again, or copy the sign-in link into \
the browser you use.";

pub const LINK_LABEL: &str = "Connection link or server address";

pub fn confirm_heading(link: &ConnectLink) -> String {
    format!("Is this your Purser at {}?", host_line(&link.server))
}

pub const CONFIRM_HELP: &str = "Purser for Linux will trust only this certificate authority for \
this server. Compare the fingerprint with the one “purser admin connect-link” prints on the \
machine Purser runs on (or the server log line “https port ready authority=…”). If they differ, \
do not continue.";

pub fn fingerprint_words(link: &ConnectLink) -> Option<String> {
    match link.trust {
        Trust::PurserCa(fp) => Some(format_fingerprint(&fp)),
        Trust::System => None,
    }
}

pub fn sign_in_help(server: &str) -> String {
    format!(
        "Your browser opens Purser at {server}. Sign in there as you always do (password or \
         your single sign-on), and allow this device. Then come back here."
    )
}

pub const DEVICE_LABEL: &str = "Device name";
pub const DEVICE_HELP: &str = "Shown in Purser under Settings → Agents & API → Signed-in devices.";

pub fn waiting_words(server: &str) -> String {
    format!("Waiting for your browser… Finish signing in to {server} there.")
}

/// After the server ended the grant (revoked in Signed-in devices, expired, or a refresh token
/// presented twice).
pub fn signed_out_notice(server: &str) -> String {
    format!(
        "You were signed out of {server}: this device was signed out in Purser, or its sign-in \
         expired. Sign in again to continue."
    )
}

pub const IDENTITY_HEADING: &str = "This server's identity changed";

pub fn identity_words(server: &str) -> String {
    format!(
        "The server at {server} did not present the certificate authority this app paired \
         with, so Purser for Linux will not talk to it. If Purser was reinstalled or its \
         database reset, re-pair this server with a new link from Settings → Signed-in \
         devices → Connect a device. If not, someone or something may be intercepting the \
         connection (some hotel and guest Wi-Fi networks do): do not re-pair; try again on a \
         network you trust."
    )
}

/// Any other reason a link or an address was not accepted.
pub fn could_not_connect(server: &str, why: &crate::net::NetError) -> String {
    crate::kit::values::full_stop(&format!("Could not connect to {server}: {why}"))
}

/// The refusal when a link's fingerprint does not match the server on first contact.
pub fn wrong_fingerprint(server: &str, presented: Option<[u8; 32]>) -> String {
    let seen = presented
        .map(|fp| format!(" It presented {}.", format_fingerprint(&fp)))
        .unwrap_or_default();
    format!(
        "The server at {server} did not present the certificate authority in this link, so \
         Purser for Linux will not connect.{seen} Copy the link again from Settings → Signed-in \
         devices → Connect a device; if it still fails, something may be intercepting the \
         connection."
    )
}

pub fn keyring_missing(why: &str) -> String {
    format!(
        "No keyring answered ({why}), so this sign-in is kept only until Purser for Linux \
         quits. Install or unlock a Secret Service keyring (GNOME Keyring, KWallet) to stay \
         signed in."
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_connect_link_on_the_clipboard_is_offered() {
        let link = "purser://connect?url=https%3A%2F%2Fpurser.example.com%3A8443&fp=sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
        assert_eq!(
            clipboard_link(&format!("  {link}\n")).as_deref(),
            Some(link)
        );
        assert!(clipboard_link("https://purser.example.com").is_none());
        assert!(clipboard_link("purser://connect?nothing").is_none());
        assert!(NEW_SERVER_HELP.contains("purser admin connect-link"));
    }
}
