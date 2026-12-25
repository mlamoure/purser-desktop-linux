//! The app's appearance, as one GPUI global: the resolved [`Theme`], the UI font and the
//! reduced-motion setting (DESIGN.md §7).
//!
//! Views never hold colours: they read [`tokens`] (or [`Appearance::global`]) while rendering,
//! so a desktop theme change redraws every window with the new tokens and no view keeps a stale
//! copy. [`init`] starts the desktop watchers ([`crate::desktop`]); each event re-resolves the
//! theme, first source that applies:
//!
//! 1. Omarchy's `colors.toml` (monospace UI font);
//! 2. the Settings portal's colour scheme and accent (the desktop's UI font);
//! 3. the fallback (the web app's tokens), light or dark as the window appearance says.
//!
//! The same tokens are pushed into `gpui-component`'s theme so its widgets (inputs, the command
//! palette, the header bar) match.

use crate::desktop::{self, ThemeEvent};
use crate::fonts;
use crate::report;
use crate::theme::{self, Rgb, Theme, Tokens};
use gpui::{App, AppContext as _, Global, Hsla, SharedString, rgb};

/// A theme token as a GPUI colour.
pub fn hsla(c: Rgb) -> Hsla {
    rgb(c.to_u32()).into()
}

#[derive(Clone, Debug)]
pub struct Appearance {
    pub theme: Theme,
    /// The family the whole UI is drawn in; `None` leaves GPUI's default.
    pub font: Option<SharedString>,
    /// Steady tints instead of glows and motion (portal `reduced-motion`).
    pub reduced_motion: bool,
    omarchy: Option<Theme>,
    portal: Option<(Option<bool>, Option<Rgb>)>,
    portal_font: Option<String>,
    system_dark: bool,
}

impl Global for Appearance {}

impl Appearance {
    pub fn global(cx: &App) -> &Appearance {
        cx.global::<Appearance>()
    }

    fn new(system_dark: bool) -> Self {
        Appearance {
            theme: theme::from_fallback(system_dark),
            font: None,
            reduced_motion: false,
            omarchy: None,
            portal: None,
            portal_font: None,
            system_dark,
        }
    }

    /// The theme the current sources give, first that applies.
    fn resolve(&self) -> Theme {
        if let Some(t) = &self.omarchy {
            t.clone()
        } else if let Some((dark, accent)) = self.portal.filter(|(d, a)| d.is_some() || a.is_some())
        {
            theme::from_portal(dark.unwrap_or(self.system_dark), accent)
        } else {
            theme::from_fallback(self.system_dark)
        }
    }

    /// The UI font for `theme`: monospace on Omarchy, the desktop's UI font elsewhere.
    fn resolve_font(&self, theme: &Theme) -> Option<SharedString> {
        let family = if theme.monospace {
            fonts::fc_match("monospace")
        } else {
            self.portal_font
                .as_deref()
                .and_then(fonts::parse_pango_font)
                .and_then(|f| fonts::fc_match(&f))
                .or_else(fonts::fallback_ui_font)
        };
        family.map(SharedString::from)
    }
}

/// The current tokens (the colours every view draws with).
pub fn tokens(cx: &App) -> Tokens {
    cx.global::<Appearance>().theme.tokens
}

/// Set the starting appearance and, when `watch` is set, follow the desktop.
pub fn init(system_dark: bool, watch: bool, cx: &mut App) {
    let mut a = Appearance::new(system_dark);
    if watch {
        a.font = a.resolve_font(&a.theme);
    }
    cx.set_global(a);
    apply(cx);
    if !watch {
        return;
    }
    let (tx, rx) = async_channel::unbounded();
    desktop::watch_omarchy(tx.clone());
    cx.background_spawn(desktop::watch_portal(tx)).detach();
    cx.spawn(async move |cx| {
        while let Ok(ev) = rx.recv().await {
            cx.update(|cx| on_event(ev, cx));
        }
    })
    .detach();
}

/// The window's light/dark appearance changed (used when no desktop source says).
pub fn set_system_dark(dark: bool, cx: &mut App) {
    if cx.global::<Appearance>().system_dark != dark {
        cx.global_mut::<Appearance>().system_dark = dark;
        reresolve(cx);
    }
}

/// Apply one desktop event (public for the in-process tests).
pub fn on_event(ev: ThemeEvent, cx: &mut App) {
    {
        let a = cx.global_mut::<Appearance>();
        match ev {
            ThemeEvent::Omarchy(Ok(t)) => a.omarchy = Some(t),
            ThemeEvent::Omarchy(Err(e)) => {
                a.omarchy = None;
                report::event(
                    cx,
                    "omarchy_theme_unusable",
                    serde_json::json!({"error": e}),
                );
            }
            ThemeEvent::NoOmarchy => a.omarchy = None,
            ThemeEvent::Portal { dark, accent } => {
                a.portal = Some((dark, accent));
                report::event(
                    cx,
                    "portal_settings",
                    serde_json::json!({"dark": dark, "accent": accent.map(|a| a.to_string())}),
                );
            }
            ThemeEvent::PortalFont(f) => {
                a.portal_font = f.clone();
                report::event(cx, "portal_font", serde_json::json!({"font": f}));
            }
            ThemeEvent::ReducedMotion(m) => a.reduced_motion = m,
        }
    }
    reresolve(cx);
}

fn reresolve(cx: &mut App) {
    let a = cx.global::<Appearance>();
    let next = a.resolve();
    let theme_changed = next != a.theme;
    // Re-resolved every time: a portal font event changes the font without changing the theme.
    let font = a.resolve_font(&next);
    let a = cx.global_mut::<Appearance>();
    let changed = theme_changed || font != a.font;
    a.theme = next;
    a.font = font;
    if changed {
        apply(cx);
    }
}

/// Push the current appearance into `gpui-component`'s theme, log it, and redraw.
fn apply(cx: &mut App) {
    let a = cx.global::<Appearance>().clone();
    let t = a.theme.tokens;
    // First gpui-component's own light or dark base, so every colour Purser does not map (its
    // buttons' secondary colours, scrollbars, the semantic tokens) suits the mode; then Purser's
    // tokens over it, through `Theme::update`, which keeps the derived tokens in step.
    let mode = if a.theme.dark {
        gpui_component::ThemeMode::Dark
    } else {
        gpui_component::ThemeMode::Light
    };
    gpui_component::Theme::change(mode, None, cx);
    gpui_component::Theme::update(cx, |ct| {
        if let Some(f) = &a.font {
            ct.font_family = f.clone();
        }
        let c = &mut ct.colors;
        c.background = hsla(t.surface);
        c.foreground = hsla(t.text);
        c.muted = hsla(t.raised);
        c.muted_foreground = hsla(t.text_secondary);
        c.border = hsla(t.border);
        c.input = hsla(t.border);
        c.ring = hsla(t.accent);
        c.caret = hsla(t.text);
        c.selection = hsla(t.selected_row);
        c.primary = hsla(t.accent);
        c.primary_hover = hsla(t.accent);
        c.primary_active = hsla(t.accent);
        c.primary_foreground = hsla(t.on_accent);
        c.accent = hsla(t.selected_row);
        c.accent_foreground = hsla(t.text);
        c.popover = hsla(t.raised);
        c.popover_foreground = hsla(t.text);
        c.list = hsla(t.raised);
        c.list_hover = hsla(t.selected_row);
        c.list_active = hsla(t.selected_row);
        c.list_active_border = hsla(t.accent);
        c.title_bar = hsla(t.sidebar);
        c.title_bar_border = hsla(t.border);
        c.sidebar = hsla(t.sidebar);
        c.sidebar_foreground = hsla(t.text);
        c.sidebar_border = hsla(t.border);
        c.status_bar = hsla(t.status_line);
        c.status_bar_border = hsla(t.border);
        c.danger = hsla(t.negative);
        c.success = hsla(t.positive);
        c.warning = hsla(t.warning);
        c.window_border = hsla(t.border);
        c.secondary = hsla(t.raised);
        c.secondary_foreground = hsla(t.text);
        c.secondary_hover = hsla(t.selected_row);
        c.secondary_active = hsla(t.selected_row);
        c.button = hsla(t.raised);
        c.button_foreground = hsla(t.text);
        c.button_hover = hsla(t.selected_row);
        c.button_active = hsla(t.selected_row);
        c.link = hsla(t.accent);
        // The kit's buttons, tabs and segments (DESIGN.md §17.4, `kit::controls`): the main
        // action in the accent, its hover moved away from the label's colour so the label keeps
        // its contrast; the destructive button tinted with the negative colour.
        c.button_primary = hsla(t.accent);
        c.button_primary_foreground = hsla(t.on_accent);
        c.button_primary_hover = hsla(crate::kit::controls::main_hover(&t, 0.12));
        c.button_primary_active = hsla(crate::kit::controls::main_hover(&t, 0.2));
        c.button_danger = hsla(t.negative).opacity(0.1);
        c.button_danger_foreground = hsla(t.negative);
        c.button_danger_hover = hsla(t.negative).opacity(0.18);
        c.button_danger_active = hsla(t.negative).opacity(0.26);
        c.tab_foreground = hsla(t.text_secondary);
        c.tab_active_foreground = hsla(t.text);
        c.tab_bar_segmented = hsla(t.border);
    });
    report::event(
        cx,
        "theme_applied",
        serde_json::json!({
            "summary": a.theme.summary(),
            "source": a.theme.source.to_string(),
            "dark": a.theme.dark,
            "accent": t.accent.to_string(),
            "surface": t.surface.to_string(),
            "sidebar": t.sidebar.to_string(),
            "text": t.text.to_string(),
            "agent": t.agent.to_string(),
            "font": a.font.as_ref().map(|f| f.to_string()),
            "monospace": a.theme.monospace,
            "adjusted_for_contrast": a.theme.adjusted,
        }),
    );
    cx.refresh_windows();
}
