//! Desktop services: the theme sources (Omarchy `colors.toml`, the XDG Settings portal's colour
//! scheme, accent, UI font and reduced motion) and the OpenURI portal for opening the browser.
//! [`crate::appearance`] turns their events into the app's theme.

use crate::theme::{self, Rgb, Theme};
use ashpd::desktop::settings::ReducedMotion;
use futures::StreamExt as _;
use std::os::unix::fs::MetadataExt as _;
use std::path::PathBuf;
use std::time::Duration;

#[derive(Clone, Debug)]
pub enum ThemeEvent {
    /// The current Omarchy theme (or why it could not be used).
    Omarchy(Result<Theme, String>),
    /// No Omarchy theme on this machine (any more).
    NoOmarchy,
    /// The portal's colour scheme and accent; `None` where the portal has no value.
    Portal {
        dark: Option<bool>,
        accent: Option<Rgb>,
    },
    /// The portal's `org.gnome.desktop.interface font-name` (a Pango description), if served.
    PortalFont(Option<String>),
    /// The portal's `org.freedesktop.appearance reduced-motion`.
    ReducedMotion(bool),
}

/// `~/.local/state/omarchy/current/theme`, where Omarchy keeps the active theme.
pub fn omarchy_theme_dir() -> Option<PathBuf> {
    std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/state/omarchy/current/theme"))
}

fn read_omarchy(dir: &std::path::Path) -> Result<Theme, String> {
    let colors = std::fs::read_to_string(dir.join("colors.toml")).map_err(|e| e.to_string())?;
    let name = std::fs::read_to_string(dir.with_file_name("theme.name"))
        .map(|s| s.trim().to_string())
        .unwrap_or_else(|_| "current".into());
    theme::from_omarchy(&colors, &name).map_err(|e| e.to_string())
}

/// Watch Omarchy's theme. `omarchy-theme-set` replaces the whole directory (`rm -rf` then `mv`),
/// so an inotify watch on the old file would go stale; polling the path's identity (inode,
/// mtime, size) every 250 ms survives the swap and costs nothing measurable.
pub fn watch_omarchy(tx: async_channel::Sender<ThemeEvent>) {
    let Some(dir) = omarchy_theme_dir() else {
        return;
    };
    std::thread::Builder::new()
        .name("omarchy-theme".into())
        .spawn(move || {
            let mut last: Option<Option<(u64, i64, i64, u64)>> = None;
            loop {
                let id = std::fs::metadata(dir.join("colors.toml"))
                    .ok()
                    .map(|m| (m.ino(), m.mtime(), m.mtime_nsec(), m.len()));
                if last.as_ref() != Some(&id) {
                    let event = match id {
                        Some(_) => ThemeEvent::Omarchy(read_omarchy(&dir)),
                        None => ThemeEvent::NoOmarchy,
                    };
                    if tx.send_blocking(event).is_err() {
                        return;
                    }
                    last = Some(id);
                }
                std::thread::sleep(Duration::from_millis(250));
            }
        })
        .expect("spawn theme watcher");
}

const GNOME_INTERFACE: &str = "org.gnome.desktop.interface";
const FONT_NAME: &str = "font-name";

fn accent_from_portal(c: ashpd::desktop::Color) -> Option<Rgb> {
    let ch = |v: f64| (0.0..=1.0).contains(&v).then(|| (v * 255.0).round() as u8);
    Some(Rgb::new(ch(c.red())?, ch(c.green())?, ch(c.blue())?))
}

fn is_dark(s: ashpd::desktop::settings::ColorScheme) -> Option<bool> {
    use ashpd::desktop::settings::ColorScheme;
    match s {
        ColorScheme::PreferDark => Some(true),
        ColorScheme::PreferLight => Some(false),
        ColorScheme::NoPreference => None,
    }
}

/// Read the portal's colour scheme and accent, then follow their changes.
pub async fn watch_portal(tx: async_channel::Sender<ThemeEvent>) {
    let settings = match ashpd::desktop::settings::Settings::new().await {
        Ok(s) => s,
        Err(e) => {
            log::info!("no XDG Settings portal: {e}");
            return;
        }
    };
    let mut dark = settings.color_scheme().await.ok().and_then(is_dark);
    let mut accent = settings
        .accent_color()
        .await
        .ok()
        .and_then(accent_from_portal);
    if tx.send(ThemeEvent::Portal { dark, accent }).await.is_err() {
        return;
    }
    let font = settings
        .read::<String>(GNOME_INTERFACE, FONT_NAME)
        .await
        .ok();
    let reduced = settings
        .reduced_motion()
        .await
        .is_ok_and(|m| m == ReducedMotion::ReducedMotion);
    if tx.send(ThemeEvent::PortalFont(font)).await.is_err()
        || tx.send(ThemeEvent::ReducedMotion(reduced)).await.is_err()
    {
        return;
    }
    enum Change {
        Scheme(Option<bool>),
        Accent(Option<Rgb>),
        Font(Option<String>),
        Motion(bool),
    }
    let schemes = match settings.receive_color_scheme_changed().await {
        Ok(s) => s.map(|s| Change::Scheme(is_dark(s))).boxed(),
        Err(e) => {
            log::warn!("portal colour-scheme changes unavailable: {e}");
            futures::stream::pending().boxed()
        }
    };
    let accents = match settings.receive_accent_color_changed().await {
        Ok(s) => s.map(|c| Change::Accent(accent_from_portal(c))).boxed(),
        Err(e) => {
            log::warn!("portal accent changes unavailable: {e}");
            futures::stream::pending().boxed()
        }
    };
    let fonts = match settings
        .receive_setting_changed_with_args::<String>(GNOME_INTERFACE, FONT_NAME)
        .await
    {
        Ok(s) => s.map(|f| Change::Font(f.ok())).boxed(),
        Err(_) => futures::stream::pending().boxed(),
    };
    let motion = match settings.receive_reduced_motion_changed().await {
        Ok(s) => s
            .map(|m| Change::Motion(m == ReducedMotion::ReducedMotion))
            .boxed(),
        Err(_) => futures::stream::pending().boxed(),
    };
    let mut changes = futures::stream::select_all([schemes, accents, fonts, motion]);
    while let Some(change) = changes.next().await {
        let event = match change {
            Change::Scheme(d) => {
                dark = d;
                ThemeEvent::Portal { dark, accent }
            }
            Change::Accent(a) => {
                accent = a;
                ThemeEvent::Portal { dark, accent }
            }
            Change::Font(f) => ThemeEvent::PortalFont(f),
            Change::Motion(m) => ThemeEvent::ReducedMotion(m),
        };
        if tx.send(event).await.is_err() {
            return;
        }
    }
}

/// Open `url` in the person's browser through the OpenURI portal.
pub async fn open_uri(url: &str) -> Result<(), String> {
    let uri = ashpd::Uri::parse(url).map_err(|e| e.to_string())?;
    ashpd::desktop::open_uri::OpenFileRequest::default()
        .ask(false)
        .send_uri(&uri)
        .await
        .and_then(|r| r.response())
        .map_err(|e| format!("OpenURI portal: {e}"))
}
