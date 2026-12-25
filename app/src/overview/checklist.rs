//! The Overview's "Finish setting up" checklist and "New bank accounts" card (findings O1, O5),
//! as the web's `components/FirstRunChecklist.tsx`: administrators only, each item from an
//! existing admin read, an item whose read failed left out rather than guessed.
//!
//! - key: `GET /config` `encryption.key_acknowledged_at`
//! - feed: `GET /connections`, any connection
//! - map: `GET /connections/{id}/discovered` (fetched connections only): open until the first
//!   bank account is mapped
//! - agent: `GET /tokens`, any API token
//!
//! The card's Dismiss is remembered on this computer (`overview.toml` in the app's config
//! directory), as the web remembers it per browser. The New bank accounts card names each feed
//! account no Purser account receives and nobody ignored, once setup's own mapping is done.

use crate::grant::Grant;
use crate::nav::Route;
use serde::Deserialize;
use serde_json::Value;
use std::path::Path;

/// One step of the checklist.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub id: &'static str,
    pub label: String,
    /// Why it is open, in a sentence (shown while it is to do).
    pub detail: Option<String>,
    pub done: bool,
    /// Where the step is done, and the link's words.
    pub route: Route,
    pub action: &'static str,
}

/// A feed account waiting to be mapped or ignored.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Waiting {
    pub name: String,
    pub bank: Option<String>,
}

/// What the two cards show.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Setup {
    pub items: Vec<Item>,
    /// Every discovered-accounts read answered (a failed read is never "nothing waiting").
    pub ready: bool,
    pub mapped: usize,
    pub waiting: Vec<Waiting>,
}

/// One feed account of `GET /connections/{id}/discovered`.
#[derive(Clone, Debug, Deserialize)]
pub struct Discovered {
    pub external_id: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub org: Option<String>,
    #[serde(default)]
    pub mapped_account_id: Option<String>,
    #[serde(default)]
    pub ignored: bool,
}

/// One connection's discovered accounts: `None` before its first fetch, `Some(Err(()))` when
/// the read failed.
pub type Delivered = Option<Result<Vec<Discovered>, ()>>;

/// The reads, as they answered (`None`: failed).
pub struct Reads {
    pub config: Option<Value>,
    pub tokens: Option<Vec<Value>>,
    /// Each connection's `last_fetch_at` (fetched or not) and its discovered accounts (`None`
    /// when not fetched yet, `Some(Err)` when the read failed).
    pub connections: Option<Vec<Delivered>>,
}

fn settings(section: &str) -> Route {
    Route::Settings {
        section: section.into(),
    }
}

/// "A, B (Bank) and 2 more", as the web names the waiting accounts.
pub fn names(accounts: &[Waiting]) -> String {
    let shown: Vec<String> = accounts
        .iter()
        .take(3)
        .map(|a| match &a.bank {
            Some(b) => format!("{} ({b})", a.name),
            None => a.name.clone(),
        })
        .collect();
    let more = accounts.len().saturating_sub(shown.len());
    let mut s = shown.join(", ");
    if more > 0 {
        s.push_str(&format!(" and {more} more"));
    }
    s
}

/// The cards from the reads, in the web's words.
pub fn build(reads: Reads) -> Setup {
    let mut setup = Setup {
        ready: true,
        ..Setup::default()
    };
    if let Some(config) = &reads.config {
        setup.items.push(Item {
            id: "key",
            label: "Record your encryption key".into(),
            detail: Some(
                "Nobody has confirmed saving this instance's encryption key. Without it a \
                 restored backup cannot be read."
                    .into(),
            ),
            done: !config["encryption"]["key_acknowledged_at"].is_null(),
            route: settings("setup"),
            action: "Show and record the key",
        });
    }
    match &reads.connections {
        Some(connections) => {
            for c in connections.iter().flatten() {
                match c {
                    Ok(accounts) => {
                        for a in accounts {
                            if a.mapped_account_id.is_some() {
                                setup.mapped += 1;
                            } else if !a.ignored {
                                setup.waiting.push(Waiting {
                                    name: a.name.clone().unwrap_or_else(|| a.external_id.clone()),
                                    bank: a.org.clone(),
                                });
                            }
                        }
                    }
                    Err(()) => setup.ready = false,
                }
            }
            setup.items.push(Item {
                id: "feed",
                label: "Connect a SimpleFIN bank feed (optional)".into(),
                detail: Some("No bank feed is connected, so nothing imports on its own.".into()),
                done: !connections.is_empty(),
                route: settings("connections"),
                action: "Connect a feed",
            });
            // Open until one bank account is mapped; left out while nothing is delivered yet.
            if setup.ready && (setup.mapped == 0) != setup.waiting.is_empty() {
                setup.items.push(Item {
                    id: "map",
                    label: "Map your bank accounts".into(),
                    detail: (!setup.waiting.is_empty()).then(|| {
                        format!(
                            "Not in Purser yet: {}. Map each to a Purser account, or ignore it.",
                            names(&setup.waiting)
                        )
                    }),
                    done: setup.waiting.is_empty(),
                    route: settings("connections"),
                    action: "Map accounts",
                });
            }
        }
        None => setup.ready = false,
    }
    if let Some(tokens) = &reads.tokens {
        setup.items.push(Item {
            id: "agent",
            label: "Connect your AI agent".into(),
            detail: Some(
                "No agent token exists yet, so no agent can read or write this ledger.".into(),
            ),
            done: tokens.iter().any(|t| t["kind"] == "api"),
            route: settings("agents"),
            action: "Create a token",
        });
    }
    setup
}

impl Setup {
    /// The checklist shows while any step is open.
    pub fn checklist_open(&self) -> bool {
        self.items.iter().any(|i| !i.done)
    }

    /// The New bank accounts card: after setup's mapping, while accounts wait.
    pub fn new_accounts(&self) -> &[Waiting] {
        if !self.ready || self.mapped == 0 {
            return &[];
        }
        &self.waiting
    }
}

/// The New bank accounts card's title and sentence.
pub fn new_accounts_words(n: usize) -> (String, String) {
    let one = n == 1;
    (
        format!(
            "{n} bank account{} not in Purser yet",
            if one { "" } else { "s" }
        ),
        format!(
            "Your bank feed delivers {}, and no Purser account receives {}. Map {} to import its \
             transactions, or ignore {} if it is a duplicate or does not belong here.",
            if one {
                "this account"
            } else {
                "these accounts"
            },
            if one { "it" } else { "them" },
            if one { "it" } else { "each" },
            if one { "it" } else { "one" },
        ),
    )
}

/// Read what the cards need; `None` for a person who is not an administrator (the reads are
/// administrators').
pub async fn load(api: &Grant) -> Option<Setup> {
    let me = api.get_json::<Value>("/auth/me").await.ok()?;
    if me["user"]["role"] != "admin" {
        return None;
    }
    #[derive(Deserialize)]
    struct Feed {
        id: String,
        #[serde(default)]
        last_fetch_at: Option<String>,
    }
    let (config, tokens, feeds) = tokio::join!(
        api.get_json::<Value>("/config"),
        api.get_list::<Value>("/tokens"),
        api.get_list::<Feed>("/connections")
    );
    let connections = match feeds {
        Ok(feeds) => {
            let mut out = Vec::new();
            for f in feeds {
                if f.last_fetch_at.is_none() {
                    out.push(None);
                    continue;
                }
                let path = format!("/connections/{}/discovered", f.id);
                out.push(Some(
                    api.get_list::<Discovered>(&path).await.map_err(|_| ()),
                ));
            }
            Some(out)
        }
        Err(_) => None,
    };
    Some(build(Reads {
        config: config.ok(),
        tokens: tokens.ok(),
        connections,
    }))
}

const FILE: &str = "overview.toml";

/// Whether the person dismissed the checklist on this computer.
pub fn dismissed(dir: &Path) -> bool {
    std::fs::read_to_string(dir.join(FILE))
        .ok()
        .and_then(|t| t.parse::<toml::Table>().ok())
        .and_then(|t| t.get("checklist_dismissed").and_then(|v| v.as_bool()))
        .unwrap_or(false)
}

/// Remember Dismiss (written whole, then renamed into place).
pub fn dismiss(dir: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let tmp = dir.join(format!("{FILE}.tmp"));
    std::fs::write(&tmp, "checklist_dismissed = true\n")?;
    std::fs::rename(tmp, dir.join(FILE))
}
