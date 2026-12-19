use purser_desktop::theme::{self, Rgb, Source, contrast};

const TOKYO_NIGHT: &str =
    include_str!("../../tests/desktop/fixtures/omarchy-themes/tokyo-night/colors.toml");
const LATTE: &str =
    include_str!("../../tests/desktop/fixtures/omarchy-themes/catppuccin-latte/colors.toml");

#[test]
fn omarchy_keys_map_onto_purser_tokens() {
    let t = theme::from_omarchy(TOKYO_NIGHT, "tokyo-night").unwrap();
    assert_eq!(
        t.source,
        Source::Omarchy {
            name: "tokyo-night".into()
        }
    );
    assert!(t.dark && t.monospace);
    assert_eq!(t.tokens.surface, Rgb::parse_hex("#1a1b26").unwrap());
    assert_eq!(t.tokens.sidebar, Rgb::parse_hex("#13141c").unwrap());
    assert_eq!(t.tokens.status_line, Rgb::parse_hex("#0e0e14").unwrap());
    assert_eq!(t.tokens.accent, Rgb::parse_hex("#7aa2f7").unwrap());
    assert_eq!(t.tokens.agent, Rgb::parse_hex("#bb9af7").unwrap());
}

#[test]
fn every_text_pairing_passes_contrast() {
    for (src, name) in [(TOKYO_NIGHT, "tokyo-night"), (LATTE, "catppuccin-latte")] {
        let t = theme::from_omarchy(src, name).unwrap().tokens;
        for bg in [
            t.surface,
            t.sidebar,
            t.raised,
            t.selected_row,
            t.status_line,
        ] {
            assert!(contrast(t.text, bg) >= 4.5, "{name}: text on {bg}");
            assert!(
                contrast(t.text_secondary, bg) >= 4.5,
                "{name}: secondary on {bg}"
            );
        }
        for c in [t.positive, t.negative, t.warning, t.agent] {
            assert!(contrast(c, t.surface) >= 4.5, "{name}: {c} on surface");
        }
        assert!(
            contrast(t.on_accent, t.accent) >= 4.5,
            "{name}: button text"
        );
    }
}

#[test]
fn a_failing_theme_colour_is_adjusted_not_shown() {
    // Catppuccin Latte's yellow (#df8e1d) is about 2.2:1 on its light background.
    let t = theme::from_omarchy(LATTE, "catppuccin-latte").unwrap();
    assert!(t.adjusted.contains(&"warning"));
    assert_ne!(t.tokens.warning, Rgb::parse_hex("#df8e1d").unwrap());
}

#[test]
fn broken_colors_toml_is_reported() {
    assert!(theme::from_omarchy("background = \"#000000\"", "x").is_err());
    assert!(theme::from_omarchy("not toml [", "x").is_err());
    let bad = TOKYO_NIGHT.replace("accent = \"#7aa2f7\"", "accent = \"blue\"");
    assert!(
        theme::from_omarchy(&bad, "x")
            .unwrap_err()
            .to_string()
            .contains("accent")
    );
}

#[test]
fn portal_accent_replaces_the_fallback_accent() {
    let purple = Rgb::parse_hex("#9141ac").unwrap();
    let t = theme::from_portal(true, Some(purple));
    assert!(t.dark);
    assert_eq!(t.source.to_string(), "portal dark accent #9141ac");
    assert!(contrast(t.tokens.accent, t.tokens.surface) >= 3.0);
    assert_eq!(
        theme::from_portal(false, None).tokens.accent,
        theme::fallback(false).accent
    );
}

#[test]
fn fallbacks_pass_contrast_unchanged() {
    for dark in [false, true] {
        assert!(
            theme::from_fallback(dark).adjusted.is_empty(),
            "fallback dark={dark} needed adjusting"
        );
    }
}
