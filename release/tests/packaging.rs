//! The packages agree with each other and with the app: one version, one app id, one binary name,
//! and the Flatpak asks for exactly the permissions DESIGN.md §14 L25 allows.

use purser_release::{APP_ID, BINARY, version};
use std::fs;
use std::path::{Path, PathBuf};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .to_path_buf()
}

fn read(rel: &str) -> String {
    fs::read_to_string(root().join(rel)).unwrap_or_else(|e| panic!("{rel}: {e}"))
}

/// The value of the first line `key<sep>value` (quotes trimmed).
fn value_of(text: &str, key: &str, sep: &str) -> String {
    text.lines()
        .find_map(|l| l.trim_start().strip_prefix(&format!("{key}{sep}")))
        .unwrap_or_else(|| panic!("no {key}"))
        .trim()
        .trim_matches(['"', '\''])
        .to_owned()
}

#[test]
fn every_package_carries_the_workspace_version() {
    let v = version::current().to_string();
    assert_eq!(value_of(&read("packaging/aur/PKGBUILD"), "pkgver", "="), v);
    assert_eq!(
        value_of(&read("packaging/aur/.SRCINFO"), "pkgver", " = "),
        v
    );
    let metainfo = read(&format!("packaging/linux/{APP_ID}.metainfo.xml"));
    let newest = metainfo
        .split("<release version=\"")
        .nth(1)
        .and_then(|s| s.split('"').next())
        .expect("a <release> in the metainfo");
    assert_eq!(newest, v, "the newest metainfo release is this version");
}

#[test]
fn every_package_uses_the_one_app_id() {
    let env = read("packaging/app.env");
    assert_eq!(value_of(&env, "PURSER_APP_ID", "="), APP_ID);
    let manifest = read(&format!("packaging/flatpak/{APP_ID}.yml"));
    assert_eq!(value_of(&manifest, "id", ": "), APP_ID);
    assert_eq!(value_of(&manifest, "command", ": "), BINARY);
    let desktop = read(&format!("packaging/linux/{APP_ID}.desktop"));
    assert_eq!(value_of(&desktop, "Icon", "="), APP_ID);
    assert_eq!(value_of(&desktop, "StartupWMClass", "="), APP_ID);
    assert_eq!(value_of(&desktop, "Exec", "="), format!("{BINARY} %u"));
    assert!(desktop.contains("MimeType=x-scheme-handler/purser;"));
    let metainfo = read(&format!("packaging/linux/{APP_ID}.metainfo.xml"));
    assert!(metainfo.contains(&format!("<id>{APP_ID}</id>")));
    assert!(metainfo.contains(&format!("<binary>{BINARY}</binary>")));
    assert!(
        root()
            .join(format!("packaging/linux/{APP_ID}.svg"))
            .exists()
    );
}

/// The icon is the web app's drawing (server decision 429): the P in white on Purser's green.
#[test]
fn the_icon_is_pursers_own() {
    let svg = read(&format!("packaging/linux/{APP_ID}.svg"));
    for part in [
        r##"<rect width="32" height="32" rx="7" fill="#046c3d"/>"##,
        r#"d="M11 24V8h7.2c3.2 0 5.3 2 5.3 5s-2.1 5-5.3 5H14.6v6z""#,
        r##"stroke="#ffffff" stroke-width="2.6""##,
        r#"width="128" height="128""#,
    ] {
        assert!(svg.contains(part), "the icon has {part}");
    }
}

#[test]
fn the_shipped_crate_is_a_workspace_member() {
    let env = read("packaging/app.env");
    let krate = value_of(&env, "PURSER_CRATE", "=");
    let lock = read("Cargo.lock");
    assert!(
        lock.contains(&format!("name = \"{krate}\"")),
        "{krate} is not in Cargo.lock"
    );
}

#[test]
fn the_flatpak_asks_for_nothing_broader() {
    // DESIGN.md §14 L25. Adding a permission is a design decision: change it there first.
    let allowed = [
        "--socket=wayland",
        "--socket=fallback-x11",
        "--share=ipc",
        "--device=dri",
        "--share=network",
        "--talk-name=org.freedesktop.secrets",
        "--talk-name=org.a11y.Bus",
        "--filesystem=~/.local/state/omarchy:ro",
        "--filesystem=xdg-config/fontconfig:ro",
        "--filesystem=xdg-config/kdeglobals:ro",
    ];
    let manifest = read(&format!("packaging/flatpak/{APP_ID}.yml"));
    let args: Vec<&str> = manifest
        .lines()
        .skip_while(|l| !l.starts_with("finish-args:"))
        .skip(1)
        .take_while(|l| l.starts_with("  - "))
        .map(|l| l.trim_start_matches("  - ").trim())
        .collect();
    assert_eq!(args, allowed);
}
