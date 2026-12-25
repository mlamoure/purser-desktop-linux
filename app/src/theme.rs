//! Appearance follows the desktop (DESIGN.md §7): Omarchy's `colors.toml` first, then the XDG
//! Settings portal (colour scheme + accent), then Purser's own fallback themes. Every text pairing
//! is checked for contrast and adjusted toward the foreground, never shown failing.

use std::collections::HashMap;
use std::fmt;

/// An sRGB colour. (Colours, not money: floats are fine here.)
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Rgb {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl Rgb {
    pub const fn new(r: u8, g: u8, b: u8) -> Self {
        Rgb { r, g, b }
    }

    pub fn parse_hex(s: &str) -> Option<Self> {
        let h = s.trim().trim_start_matches('#');
        if h.len() != 6 {
            return None;
        }
        let v = u32::from_str_radix(h, 16).ok()?;
        Some(Rgb::new((v >> 16) as u8, (v >> 8) as u8, v as u8))
    }

    pub fn to_u32(self) -> u32 {
        (u32::from(self.r) << 16) | (u32::from(self.g) << 8) | u32::from(self.b)
    }

    fn channel_lum(c: u8) -> f64 {
        let c = f64::from(c) / 255.0;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    }

    pub fn luminance(self) -> f64 {
        0.2126 * Self::channel_lum(self.r)
            + 0.7152 * Self::channel_lum(self.g)
            + 0.0722 * Self::channel_lum(self.b)
    }

    /// Linear mix in sRGB space: `t` = 0 gives self, 1 gives `other`.
    pub fn mix(self, other: Rgb, t: f64) -> Rgb {
        let m = |a: u8, b: u8| (f64::from(a) + (f64::from(b) - f64::from(a)) * t).round() as u8;
        Rgb::new(m(self.r, other.r), m(self.g, other.g), m(self.b, other.b))
    }
}

impl fmt::Display for Rgb {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "#{:02x}{:02x}{:02x}", self.r, self.g, self.b)
    }
}

/// WCAG contrast ratio between two colours.
pub fn contrast(a: Rgb, b: Rgb) -> f64 {
    let (la, lb) = (a.luminance(), b.luminance());
    let (hi, lo) = if la > lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}

/// Move `fg` toward `toward` in small steps until it reaches `min` against `bg`; if even
/// `toward` is not enough, continue toward black or white, whichever contrasts more.
pub fn ensure_contrast(fg: Rgb, bg: Rgb, min: f64, toward: Rgb) -> Rgb {
    if contrast(fg, bg) >= min {
        return fg;
    }
    for step in 1..=20 {
        let c = fg.mix(toward, f64::from(step) / 20.0);
        if contrast(c, bg) >= min {
            return c;
        }
    }
    let extreme = if bg.luminance() > 0.18 {
        Rgb::new(0, 0, 0)
    } else {
        Rgb::new(255, 255, 255)
    };
    for step in 1..=20 {
        let c = toward.mix(extreme, f64::from(step) / 20.0);
        if contrast(c, bg) >= min {
            return c;
        }
    }
    extreme
}

/// Purser's semantic tokens (DESIGN.md §7 table).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tokens {
    pub surface: Rgb,
    pub sidebar: Rgb,
    pub status_line: Rgb,
    pub raised: Rgb,
    pub selected_row: Rgb,
    pub text: Rgb,
    pub text_secondary: Rgb,
    pub border: Rgb,
    pub accent: Rgb,
    pub on_accent: Rgb,
    pub positive: Rgb,
    pub negative: Rgb,
    pub warning: Rgb,
    pub agent: Rgb,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Source {
    Omarchy { name: String },
    Portal { dark: bool, accent: Option<Rgb> },
    Fallback { dark: bool },
}

impl fmt::Display for Source {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Source::Omarchy { name } => write!(f, "omarchy {name}"),
            Source::Portal { dark, accent } => {
                write!(f, "portal {}", if *dark { "dark" } else { "light" })?;
                match accent {
                    Some(a) => write!(f, " accent {a}"),
                    None => write!(f, " no accent"),
                }
            }
            Source::Fallback { dark } => {
                write!(f, "fallback {}", if *dark { "dark" } else { "light" })
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Theme {
    pub tokens: Tokens,
    pub source: Source,
    pub dark: bool,
    /// Omarchy themes use the terminal's monospace font for the whole UI.
    pub monospace: bool,
    /// Token names whose colour was adjusted to pass contrast.
    pub adjusted: Vec<&'static str>,
}

impl Theme {
    /// One line for the status bar and the accessibility tree; the harness asserts on it.
    pub fn summary(&self) -> String {
        format!(
            "Theme {} · accent {} · surface {}",
            self.source, self.tokens.accent, self.tokens.surface
        )
    }
}

/// The fallback palettes: the web app's own light and dark tokens (frontend `index.css`,
/// OKLCH converted to sRGB), mapped onto Purser's tokens: surface = background, sidebar and
/// raised = card, status line = muted, selected row = primary at 10% over card, text =
/// foreground, secondary text = muted-foreground, accent = primary, positive = success,
/// negative = destructive, agent = agent. The only colours the app defines itself (CLAUDE.md).
pub fn fallback(dark: bool) -> Tokens {
    if dark {
        Tokens {
            surface: Rgb::new(0x0c, 0x10, 0x15),
            sidebar: Rgb::new(0x15, 0x18, 0x1f),
            status_line: Rgb::new(0x22, 0x27, 0x2d),
            raised: Rgb::new(0x15, 0x18, 0x1f),
            selected_row: Rgb::new(0x1b, 0x2a, 0x2c),
            text: Rgb::new(0xe8, 0xeb, 0xef),
            text_secondary: Rgb::new(0xa5, 0xab, 0xb5),
            border: Rgb::new(0x34, 0x38, 0x3f),
            accent: Rgb::new(0x4f, 0xcb, 0x9c),
            on_accent: Rgb::new(0x04, 0x16, 0x0e),
            positive: Rgb::new(0x62, 0xd8, 0xa6),
            negative: Rgb::new(0xf9, 0x76, 0x76),
            warning: Rgb::new(0xf3, 0xbd, 0x5c),
            agent: Rgb::new(0xb9, 0xb8, 0xff),
        }
    } else {
        Tokens {
            surface: Rgb::new(0xf9, 0xfa, 0xfb),
            sidebar: Rgb::new(0xff, 0xff, 0xff),
            status_line: Rgb::new(0xef, 0xf2, 0xf5),
            raised: Rgb::new(0xff, 0xff, 0xff),
            selected_row: Rgb::new(0xe6, 0xf0, 0xec),
            text: Rgb::new(0x11, 0x16, 0x1f),
            text_secondary: Rgb::new(0x5d, 0x64, 0x6f),
            border: Rgb::new(0xdd, 0xe2, 0xe6),
            accent: Rgb::new(0x00, 0x6d, 0x3f),
            on_accent: Rgb::new(0xfc, 0xfc, 0xfc),
            positive: Rgb::new(0x00, 0x77, 0x52),
            negative: Rgb::new(0xcc, 0x27, 0x2e),
            warning: Rgb::new(0x9b, 0x48, 0x05),
            agent: Rgb::new(0x58, 0x47, 0xb7),
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum OmarchyError {
    Toml(String),
    Missing(&'static str),
    BadColour(&'static str, String),
}

impl fmt::Display for OmarchyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            OmarchyError::Toml(e) => write!(f, "colors.toml does not parse: {e}"),
            OmarchyError::Missing(k) => write!(f, "colors.toml has no `{k}`"),
            OmarchyError::BadColour(k, v) => write!(f, "colors.toml `{k}` = {v:?} is not #rrggbb"),
        }
    }
}

/// Map an Omarchy `colors.toml` onto Purser's tokens (DESIGN.md §7 table).
pub fn from_omarchy(colors_toml: &str, name: &str) -> Result<Theme, OmarchyError> {
    let table: HashMap<String, toml::Value> =
        toml::from_str(colors_toml).map_err(|e| OmarchyError::Toml(e.to_string()))?;
    let get = |k: &'static str| -> Result<Rgb, OmarchyError> {
        let v = table.get(k).ok_or(OmarchyError::Missing(k))?;
        let s = v
            .as_str()
            .ok_or_else(|| OmarchyError::BadColour(k, v.to_string()))?;
        Rgb::parse_hex(s).ok_or_else(|| OmarchyError::BadColour(k, s.to_string()))
    };
    let background = get("background")?;
    let dark = match table.get("mode").and_then(|m| m.as_str()) {
        Some("light") => false,
        Some("dark") => true,
        _ => background.luminance() < 0.18,
    };
    let tokens = Tokens {
        surface: background,
        sidebar: get("dark_background")?,
        status_line: get("darker_background")?,
        raised: get("lighter_background")?,
        selected_row: get("selection")?,
        text: get("bright_foreground")?,
        text_secondary: get("foreground")?,
        border: get("muted")?,
        accent: get("accent")?,
        on_accent: background,
        positive: get("green")?,
        negative: get("red")?,
        warning: get("yellow")?,
        agent: get("bright_magenta")?,
    };
    let mut theme = Theme {
        tokens,
        source: Source::Omarchy {
            name: name.to_string(),
        },
        dark,
        monospace: true,
        adjusted: Vec::new(),
    };
    enforce_contrast(&mut theme);
    Ok(theme)
}

/// Light/dark from the portal's `color-scheme`, the accent from `accent-color`.
pub fn from_portal(dark: bool, accent: Option<Rgb>) -> Theme {
    let mut tokens = fallback(dark);
    if let Some(a) = accent {
        tokens.accent = a;
        tokens.on_accent = if contrast(Rgb::new(255, 255, 255), a) >= contrast(Rgb::new(0, 0, 0), a)
        {
            Rgb::new(255, 255, 255)
        } else {
            Rgb::new(0, 0, 0)
        };
    }
    let mut theme = Theme {
        tokens,
        source: Source::Portal { dark, accent },
        dark,
        monospace: false,
        adjusted: Vec::new(),
    };
    enforce_contrast(&mut theme);
    theme
}

pub fn from_fallback(dark: bool) -> Theme {
    let mut theme = Theme {
        tokens: fallback(dark),
        source: Source::Fallback { dark },
        dark,
        monospace: false,
        adjusted: Vec::new(),
    };
    enforce_contrast(&mut theme);
    theme
}

/// Text 4.5:1 on every surface it sits on; lines and large text 3:1.
pub fn enforce_contrast(theme: &mut Theme) {
    let t = &mut theme.tokens;
    let mut adjusted = Vec::new();
    let mut fix = |name: &'static str, fg: &mut Rgb, bgs: &[Rgb], min: f64, toward: Rgb| {
        let orig = *fg;
        for bg in bgs {
            *fg = ensure_contrast(*fg, *bg, min, toward);
        }
        if *fg != orig {
            adjusted.push(name);
        }
    };
    let text_bgs = [
        t.surface,
        t.sidebar,
        t.raised,
        t.selected_row,
        t.status_line,
    ];
    let toward = t.text;
    fix("text", &mut t.text, &text_bgs, 4.5, toward);
    let toward = t.text;
    fix(
        "text_secondary",
        &mut t.text_secondary,
        &text_bgs,
        4.5,
        toward,
    );
    for (name, c) in [
        ("positive", &mut t.positive),
        ("negative", &mut t.negative),
        ("warning", &mut t.warning),
        ("agent", &mut t.agent),
    ] {
        fix(name, c, &[t.surface, t.selected_row, t.raised], 4.5, toward);
    }
    fix("accent", &mut t.accent, &[t.surface], 3.0, toward);
    let accent = t.accent;
    let on = t.on_accent;
    let mut on_accent = on;
    let extreme = if accent.luminance() > 0.18 {
        Rgb::new(0, 0, 0)
    } else {
        Rgb::new(255, 255, 255)
    };
    fix("on_accent", &mut on_accent, &[accent], 4.5, extreme);
    t.on_accent = on_accent;
    theme.adjusted = adjusted;
}
