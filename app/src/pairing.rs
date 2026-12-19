//! The paired server (DESIGN.md §3): its address, how its certificate is trusted (the pinned
//! CA's fingerprint, or system trust) and the device name. Not secret: the refresh token is in
//! the keyring ([`crate::secrets`]). One server per install in the beta.
//!
//! Stored as TOML in `$XDG_CONFIG_HOME/purser-desktop/server.toml` (inside the Flatpak, the
//! app's own config directory), written atomically.

use crate::auth::{ConnectLink, Trust, format_fingerprint, parse_fingerprint};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use url::Url;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Paired {
    pub link: ConnectLink,
    pub device_name: String,
}

#[derive(Serialize, Deserialize)]
struct File {
    server: Server,
}

#[derive(Serialize, Deserialize)]
struct Server {
    url: String,
    /// `purser_ca` or `system`, as the server's connect link says.
    trust: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    fingerprint: Option<String>,
    device_name: String,
}

/// The config directory: `$XDG_CONFIG_HOME/purser-desktop`, else `~/.config/purser-desktop`.
pub fn default_dir() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
    Some(base.join("purser-desktop"))
}

fn path(dir: &Path) -> PathBuf {
    dir.join("server.toml")
}

/// The paired server, if there is one and its file reads. A damaged file reads as none (and
/// is logged): the person pairs again.
pub fn load(dir: &Path) -> Option<Paired> {
    let text = std::fs::read_to_string(path(dir)).ok()?;
    match parse(&text) {
        Ok(p) => Some(p),
        Err(e) => {
            log::warn!("ignoring {}: {e}", path(dir).display());
            None
        }
    }
}

fn parse(text: &str) -> Result<Paired, String> {
    let f: File = toml::from_str(text).map_err(|e| e.to_string())?;
    let server = Url::parse(&f.server.url).map_err(|e| e.to_string())?;
    if server.scheme() != "https" {
        return Err("not an https address".into());
    }
    let trust = match (f.server.trust.as_str(), f.server.fingerprint) {
        ("purser_ca", Some(fp)) => {
            Trust::PurserCa(parse_fingerprint(&fp).map_err(|e| e.to_string())?)
        }
        ("system", None) => Trust::System,
        (t, _) => return Err(format!("unknown trust {t:?}")),
    };
    Ok(Paired {
        link: ConnectLink { server, trust },
        device_name: f.server.device_name,
    })
}

pub fn to_toml(p: &Paired) -> String {
    let (trust, fingerprint) = match p.link.trust {
        Trust::PurserCa(fp) => ("purser_ca", Some(format_fingerprint(&fp))),
        Trust::System => ("system", None),
    };
    let f = File {
        server: Server {
            url: p.link.server.to_string(),
            trust: trust.into(),
            fingerprint,
            device_name: p.device_name.clone(),
        },
    };
    toml::to_string(&f).expect("serializable")
}

pub fn save(dir: &Path, p: &Paired) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let tmp = dir.join("server.toml.tmp");
    std::fs::write(&tmp, to_toml(p))?;
    std::fs::rename(tmp, path(dir))
}

pub fn forget(dir: &Path) -> std::io::Result<()> {
    match std::fs::remove_file(path(dir)) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}
