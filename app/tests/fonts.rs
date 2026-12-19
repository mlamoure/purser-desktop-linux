use purser_desktop::fonts::{
    is_plasma, kdeglobals_font, parse_kde_font, parse_pango_font, user_config_dir,
};
use std::ffi::OsString;
use std::path::PathBuf;

#[test]
fn pango_descriptions_give_the_family() {
    assert_eq!(
        parse_pango_font("Adwaita Sans 11").as_deref(),
        Some("Adwaita Sans")
    );
    assert_eq!(
        parse_pango_font("Cantarell 11").as_deref(),
        Some("Cantarell")
    );
    assert_eq!(
        parse_pango_font("'Noto Sans 10.5'").as_deref(),
        Some("Noto Sans")
    );
    assert_eq!(parse_pango_font("Inter").as_deref(), Some("Inter"));
    assert_eq!(parse_pango_font("  "), None);
}

#[test]
fn kde_font_strings_give_the_family() {
    assert_eq!(
        parse_kde_font("Noto Sans,10,-1,5,50,0,0,0,0,0").as_deref(),
        Some("Noto Sans")
    );
    let kdeglobals = "[KDE]\nfont=Wrong,1\n\n[General]\nColorScheme=BreezeDark\nfont=Inter,10,-1,5,400,0,0,0,0,0,0,0,0,0,0,1\n";
    assert_eq!(kdeglobals_font(kdeglobals).as_deref(), Some("Inter"));
    assert_eq!(kdeglobals_font("[General]\nColorScheme=X\n"), None);
}

#[test]
fn plasma_sessions_are_recognised() {
    assert!(is_plasma(Some("KDE")));
    assert!(is_plasma(Some("ubuntu:KDE")));
    assert!(!is_plasma(Some("GNOME")));
    assert!(!is_plasma(None));
}

fn env<'a>(pairs: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<OsString> + 'a {
    move |k| {
        pairs
            .iter()
            .find(|(name, _)| *name == k)
            .map(|(_, v)| OsString::from(v))
    }
}

#[test]
fn the_config_dir_is_the_persons_own() {
    let host = [
        ("HOME", "/home/example"),
        ("XDG_CONFIG_HOME", "/home/example/.cfg"),
    ];
    assert_eq!(
        user_config_dir(env(&host), false),
        Some(PathBuf::from("/home/example/.cfg"))
    );
    assert_eq!(
        user_config_dir(env(&[("HOME", "/home/example")]), false),
        Some(PathBuf::from("/home/example/.config"))
    );
    assert_eq!(user_config_dir(env(&[]), false), None);
    // A relative XDG_CONFIG_HOME is not valid (XDG base directory spec): fall back.
    assert_eq!(
        user_config_dir(
            env(&[("HOME", "/home/example"), ("XDG_CONFIG_HOME", "cfg")]),
            false
        ),
        Some(PathBuf::from("/home/example/.config"))
    );
}

#[test]
fn inside_the_flatpak_the_sandboxs_config_dir_is_ignored() {
    // Flatpak points XDG_CONFIG_HOME at the app's own directory; the person's settings are at
    // HOST_XDG_CONFIG_HOME, or ~/.config.
    let sandbox = [
        ("HOME", "/home/example"),
        (
            "XDG_CONFIG_HOME",
            "/home/example/.var/app/io.github.mlamoure.Purser/config",
        ),
    ];
    assert_eq!(
        user_config_dir(env(&sandbox), true),
        Some(PathBuf::from("/home/example/.config"))
    );
    let custom = [
        ("HOME", "/home/example"),
        ("XDG_CONFIG_HOME", "/home/example/.var/app/x/config"),
        ("HOST_XDG_CONFIG_HOME", "/home/example/.cfg"),
    ];
    assert_eq!(
        user_config_dir(env(&custom), true),
        Some(PathBuf::from("/home/example/.cfg"))
    );
}
