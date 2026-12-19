//! Where the refresh token lives (DESIGN.md §3): the Secret Service (GNOME Keyring, KWallet,
//! KeePassXC…) or, inside the Flatpak, the Secret portal; never on disk in clear. One item per
//! server address: the grant is per server address (the OAuth issuer is the address the app
//! connected on, server #1330).
//!
//! When no keyring answers, the app keeps the token in memory ([`MemoryStore`]) and says so: the
//! person stays signed in until the app quits and signs in again next time.

use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// The attribute every item of this app carries; stable whatever the app ID becomes.
pub const APPLICATION: &str = "purser-desktop-linux";

pub trait SecretStore: Send + Sync {
    /// The refresh token stored for this server origin.
    fn get<'a>(&'a self, server: &'a str) -> BoxFuture<'a, Result<Option<String>, String>>;
    fn set<'a>(&'a self, server: &'a str, token: &'a str) -> BoxFuture<'a, Result<(), String>>;
    fn delete<'a>(&'a self, server: &'a str) -> BoxFuture<'a, Result<(), String>>;
    /// Whether the token survives the app quitting (false for [`MemoryStore`]).
    fn persistent(&self) -> bool;
}

/// Memory only: the tests, and the fallback when there is no keyring.
#[derive(Default)]
pub struct MemoryStore(Mutex<HashMap<String, String>>);

impl MemoryStore {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }
}

impl SecretStore for MemoryStore {
    fn get<'a>(&'a self, server: &'a str) -> BoxFuture<'a, Result<Option<String>, String>> {
        let v = self
            .0
            .lock()
            .map(|m| m.get(server).cloned())
            .map_err(|e| e.to_string());
        Box::pin(async move { v })
    }

    fn set<'a>(&'a self, server: &'a str, token: &'a str) -> BoxFuture<'a, Result<(), String>> {
        let r = self
            .0
            .lock()
            .map(|mut m| {
                m.insert(server.to_string(), token.to_string());
            })
            .map_err(|e| e.to_string());
        Box::pin(async move { r })
    }

    fn delete<'a>(&'a self, server: &'a str) -> BoxFuture<'a, Result<(), String>> {
        let r = self
            .0
            .lock()
            .map(|mut m| {
                m.remove(server);
            })
            .map_err(|e| e.to_string());
        Box::pin(async move { r })
    }

    fn persistent(&self) -> bool {
        false
    }
}

/// The desktop's keyring through oo7 (Secret Service on the host, the Secret portal in a
/// sandbox).
pub struct KeyringStore {
    keyring: oo7::Keyring,
}

impl KeyringStore {
    /// Open the default collection and unlock it (the desktop may ask the person once).
    pub async fn open() -> Result<Self, String> {
        let keyring = match oo7::Keyring::new().await {
            Ok(keyring) => keyring,
            // In a sandbox with no Secret portal backend (wlroots desktops such as Hyprland, by
            // default), use the host's Secret Service, which the Flatpak may talk to
            // (`--talk-name=org.freedesktop.secrets`). oo7 0.6 means to fall back itself but
            // returns this error first; oo7 0.7 does fall back, so this goes with the bump.
            Err(oo7::Error::File(oo7::file::Error::Portal(oo7::ashpd::Error::PortalNotFound(
                _,
            )))) => {
                log::info!("no Secret portal: using the Secret Service");
                let service = oo7::dbus::Service::new().await.map_err(|e| e.to_string())?;
                let collection = service
                    .default_collection()
                    .await
                    .map_err(|e| e.to_string())?;
                oo7::Keyring::DBus(collection)
            }
            Err(e) => return Err(e.to_string()),
        };
        keyring.unlock().await.map_err(|e| e.to_string())?;
        Ok(KeyringStore { keyring })
    }

    fn attributes(server: &str) -> [(&'static str, String); 3] {
        [
            ("application", APPLICATION.to_string()),
            ("server", server.to_string()),
            ("kind", "refresh_token".to_string()),
        ]
    }
}

impl SecretStore for KeyringStore {
    fn get<'a>(&'a self, server: &'a str) -> BoxFuture<'a, Result<Option<String>, String>> {
        Box::pin(async move {
            let items = self
                .keyring
                .search_items(&Self::attributes(server))
                .await
                .map_err(|e| e.to_string())?;
            let Some(item) = items.first() else {
                return Ok(None);
            };
            if item.is_locked().await.unwrap_or(false) {
                item.unlock().await.map_err(|e| e.to_string())?;
            }
            let secret = item.secret().await.map_err(|e| e.to_string())?;
            String::from_utf8(secret.as_bytes().to_vec())
                .map(Some)
                .map_err(|_| "the stored sign-in is not text".to_string())
        })
    }

    fn set<'a>(&'a self, server: &'a str, token: &'a str) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async move {
            let label = format!(
                "Purser for Linux sign-in ({})",
                url::Url::parse(server)
                    .map(|u| crate::auth::host_line(&u))
                    .unwrap_or_else(|_| server.to_string())
            );
            self.keyring
                .create_item(&label, &Self::attributes(server), token, true)
                .await
                .map_err(|e| e.to_string())
        })
    }

    fn delete<'a>(&'a self, server: &'a str) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async move {
            self.keyring
                .delete(&Self::attributes(server))
                .await
                .map_err(|e| e.to_string())
        })
    }

    fn persistent(&self) -> bool {
        true
    }
}
