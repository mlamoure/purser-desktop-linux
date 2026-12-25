//! Which font the UI uses (DESIGN.md §7): Omarchy's monospace on Omarchy (the terminal look),
//! the desktop's UI font elsewhere, resolved through fontconfig to a family that is installed.
//!
//! Where the UI font comes from, first that answers:
//!
//! 1. the Settings portal's `org.gnome.desktop.interface font-name` (GNOME's portal serves it;
//!    read in [`crate::desktop`]);
//! 2. KDE Plasma's `kdeglobals` `[General] font=` when the session is Plasma;
//! 3. fontconfig's `sans-serif`.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// `"Adwaita Sans 11"` → `"Adwaita Sans"`; `"Cantarell Bold 11"` keeps the style words, which
/// fontconfig then matches. Pango's description: the family, optional style words, then a size.
pub fn parse_pango_font(desc: &str) -> Option<String> {
    let desc = desc.trim().trim_matches('\'');
    let family = match desc.rsplit_once(' ') {
        Some((head, size)) if size.parse::<f32>().is_ok() || size.ends_with("px") => head,
        _ => desc,
    };
    let family = family.trim().trim_end_matches(',').trim();
    (!family.is_empty()).then(|| family.to_string())
}

/// `"Noto Sans,10,-1,5,50,0,0,0,0,0"` (Qt's font string in `kdeglobals`) → `"Noto Sans"`.
pub fn parse_kde_font(value: &str) -> Option<String> {
    let family = value.split(',').next()?.trim();
    (!family.is_empty()).then(|| family.to_string())
}

/// The `[General] font=` value of a `kdeglobals` file's text.
pub fn kdeglobals_font(text: &str) -> Option<String> {
    let mut in_general = false;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_general = line == "[General]";
        } else if in_general && let Some(v) = line.strip_prefix("font=") {
            return parse_kde_font(v);
        }
    }
    None
}

/// Whether the session is KDE Plasma (`XDG_CURRENT_DESKTOP` lists `KDE`).
pub fn is_plasma(current_desktop: Option<&str>) -> bool {
    current_desktop.is_some_and(|d| d.split(':').any(|p| p.eq_ignore_ascii_case("kde")))
}

/// The person's configuration directory, where their fontconfig settings and Plasma's
/// `kdeglobals` live. `get` reads an environment variable.
///
/// Outside a sandbox: `XDG_CONFIG_HOME`, else `~/.config`. Inside the Flatpak `XDG_CONFIG_HOME` is
/// the app's own directory; the person's is `HOST_XDG_CONFIG_HOME` (Flatpak sets it when the host
/// does), else `~/.config`, where the manifest grants read-only access to `fontconfig/` and
/// `kdeglobals` (DESIGN.md §12, L25).
pub fn user_config_dir(get: impl Fn(&str) -> Option<OsString>, sandboxed: bool) -> Option<PathBuf> {
    let absolute = |v: Option<OsString>| v.map(PathBuf::from).filter(|p| p.is_absolute());
    let var = if sandboxed {
        "HOST_XDG_CONFIG_HOME"
    } else {
        "XDG_CONFIG_HOME"
    };
    absolute(get(var)).or_else(|| absolute(get("HOME")).map(|home| home.join(".config")))
}

/// Whether the app runs inside the Flatpak sandbox.
pub fn sandboxed() -> bool {
    purser_release::logs::Packaging::detect() == purser_release::logs::Packaging::Flatpak
}

fn config_dir() -> Option<PathBuf> {
    user_config_dir(|k| std::env::var_os(k), sandboxed())
}

/// Plasma's UI font from `kdeglobals` in `config` (the person's configuration directory), when
/// the session is Plasma.
pub fn plasma_font(config: &Path) -> Option<String> {
    if !is_plasma(std::env::var("XDG_CURRENT_DESKTOP").ok().as_deref()) {
        return None;
    }
    kdeglobals_font(&std::fs::read_to_string(config.join("kdeglobals")).ok()?)
}

/// The person's monospace font by its installed name, for a path or a code beside the UI font:
/// GPUI does not resolve the generic name `monospace` (it draws a sans-serif). Asked once.
pub fn monospace() -> gpui::SharedString {
    static FAMILY: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    FAMILY
        .get_or_init(|| fc_match("monospace").unwrap_or_else(|| "monospace".into()))
        .clone()
        .into()
}

/// The installed family fontconfig picks for `pattern` (`monospace`, `sans-serif`, a family
/// name). A family that is not installed comes back as fontconfig's substitute, so the UI never
/// asks GPUI for a font it does not have.
///
/// Inside the Flatpak, fontconfig is pointed at the person's own settings (Omarchy keeps its
/// monospace choice in `~/.config/fontconfig/fonts.conf`), not the sandbox's empty ones.
pub fn fc_match(pattern: &str) -> Option<String> {
    let mut cmd = std::process::Command::new("fc-match");
    cmd.args([pattern, "-f", "%{family}"]);
    if sandboxed()
        && let Some(config) = config_dir()
    {
        cmd.env("XDG_CONFIG_HOME", config);
    }
    let out = cmd.output().ok()?;
    let s = String::from_utf8(out.stdout).ok()?;
    s.split(',')
        .next()
        .map(|f| f.trim().to_string())
        .filter(|f| !f.is_empty())
}

/// The UI font when the portal has none: Plasma's, else fontconfig's sans-serif.
pub fn fallback_ui_font() -> Option<String> {
    config_dir()
        .as_deref()
        .and_then(plasma_font)
        .and_then(|f| fc_match(&f))
        .or_else(|| fc_match("sans-serif"))
}
