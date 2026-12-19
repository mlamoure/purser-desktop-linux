//! Window chrome (DESIGN.md §8). The app asks for server-side decorations. If the compositor
//! agrees (KDE Plasma) or the window is tiled on all four sides (Hyprland, Sway), the app draws
//! no title bar. Otherwise (GNOME) it draws a header bar with the page title and real, named
//! window buttons for the controls the desktop offers, a shadow, and resize edges.
//!
//! `gpui-component`'s own window buttons have no accessible names, so the header bar uses
//! [`window_buttons`] instead.

use crate::appearance::{hsla, tokens};
use crate::report;
use gpui::{
    AnyElement, App, BoxShadow, CursorStyle, Decorations, Hitbox, HitboxBehavior, IntoElement,
    MouseButton, Pixels, Point, ResizeEdge, Role, Size, Tiling, Window, canvas, div, point,
    prelude::*, px, transparent_black,
};
use gpui_component::{Icon, IconName, Sizable as _, TitleBar};

/// How the window is framed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Chrome {
    /// The desktop draws the frame (xdg-decoration agreed).
    ServerSide,
    /// Client-side but tiled on every side: no title bar at all.
    Tiled,
    /// Client-side and floating: the app's header bar, shadow and resize edges.
    HeaderBar,
}

impl Chrome {
    pub fn of(decorations: Decorations) -> Chrome {
        match decorations {
            Decorations::Server => Chrome::ServerSide,
            Decorations::Client { tiling }
                if tiling.top && tiling.bottom && tiling.left && tiling.right =>
            {
                Chrome::Tiled
            }
            Decorations::Client { .. } => Chrome::HeaderBar,
        }
    }

    /// The words the app's event log uses (the desktop suite checks them).
    pub fn label(&self) -> &'static str {
        match self {
            Chrome::ServerSide => "server-side",
            Chrome::Tiled => "client-side, tiled: no title bar",
            Chrome::HeaderBar => "client-side: app header bar",
        }
    }
}

/// Log the chrome and the scale factor when they change.
pub fn report_changes(last: &mut Option<(Chrome, f32)>, window: &Window, cx: &App) -> Chrome {
    let chrome = Chrome::of(window.window_decorations());
    let scale = window.scale_factor();
    let prev = last.replace((chrome.clone(), scale));
    if prev.as_ref().map(|(c, _)| c) != Some(&chrome) {
        report::event(
            cx,
            "window_chrome",
            serde_json::json!({"chrome": chrome.label()}),
        );
    }
    if prev.as_ref().map(|(_, s)| *s) != Some(scale) {
        report::event(cx, "window_scale", serde_json::json!({"scale": scale}));
    }
    chrome
}

/// Minimize, maximize/restore and close, as the desktop's button layout asks for; each a real
/// button with a name (DESIGN.md §10).
pub fn window_buttons(window: &Window, cx: &App) -> impl IntoElement {
    let t = tokens(cx);
    let controls = window.window_controls();
    let maximized = window.is_maximized();
    let button = |id: &'static str, label: &'static str, icon: IconName| {
        div()
            .id(id)
            .role(Role::Button)
            .aria_label(label)
            .w(px(34.0))
            .h_full()
            .flex()
            .items_center()
            .justify_center()
            .text_color(hsla(t.text))
            .hover(move |s| s.bg(hsla(t.selected_row)))
            .cursor_pointer()
            .child(Icon::new(icon).small())
    };
    div()
        .flex()
        .h_full()
        .when(controls.minimize, |d| {
            d.child(
                button("window-minimize", "Minimize", IconName::WindowMinimize).on_click(
                    |_, window, cx| {
                        cx.stop_propagation();
                        window.minimize_window();
                    },
                ),
            )
        })
        .when(controls.maximize, |d| {
            let (label, icon) = if maximized {
                ("Restore", IconName::WindowRestore)
            } else {
                ("Maximize", IconName::WindowMaximize)
            };
            d.child(
                button("window-maximize", label, icon).on_click(|_, window, cx| {
                    cx.stop_propagation();
                    window.zoom_window();
                }),
            )
        })
        .child(
            button("window-close", "Close", IconName::WindowClose).on_click(|_, window, cx| {
                cx.stop_propagation();
                window.remove_window();
            }),
        )
}

/// The header bar: the page title and the window buttons (drag to move, double-click to
/// maximize, right-click for the window menu: `TitleBar` handles those).
pub fn header_bar(title: &str, window: &Window, cx: &App) -> impl IntoElement {
    div()
        .id("header-bar")
        .role(Role::TitleBar)
        .aria_label(title.to_string())
        .child(
            TitleBar::new()
                .window_controls(false)
                .child(div().flex_1().text_sm().child(title.to_string()))
                .child(window_buttons(window, cx)),
        )
}

/// Width of the shadow around a floating client-side window, which is also where its resize
/// edges are.
pub const SHADOW: Pixels = px(10.0);

/// Frame `content` as the chrome asks: a shadow and resize edges for a floating client-side
/// window, nothing otherwise.
pub fn decorate(content: AnyElement, window: &mut Window, cx: &App) -> AnyElement {
    let Decorations::Client { tiling } = window.window_decorations() else {
        window.set_client_inset(px(0.0));
        return div().size_full().child(content).into_any_element();
    };
    window.set_client_inset(SHADOW);
    let t = tokens(cx);
    let size = window.viewport_size();
    div()
        .id("window-frame")
        .size_full()
        .bg(transparent_black())
        .child(
            canvas(
                |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
                move |_, hitbox: Hitbox, window, _| {
                    let Some(edge) = resize_edge(window.mouse_position(), SHADOW, size, tiling)
                    else {
                        return;
                    };
                    window.set_cursor_style(cursor_for(edge), &hitbox);
                },
            )
            .size_full()
            .absolute(),
        )
        .when(!tiling.top, |d| d.pt(SHADOW))
        .when(!tiling.bottom, |d| d.pb(SHADOW))
        .when(!tiling.left, |d| d.pl(SHADOW))
        .when(!tiling.right, |d| d.pr(SHADOW))
        .on_mouse_down(MouseButton::Left, move |e, window, _| {
            if let Some(edge) = resize_edge(e.position, SHADOW, size, tiling) {
                window.start_window_resize(edge);
            }
        })
        .child(
            div()
                .id("window-content")
                .size_full()
                .overflow_hidden()
                .border_1()
                .border_color(hsla(t.border))
                .when(!(tiling.top || tiling.left), |d| d.rounded_tl(px(8.0)))
                .when(!(tiling.top || tiling.right), |d| d.rounded_tr(px(8.0)))
                .when(!(tiling.bottom || tiling.left), |d| d.rounded_bl(px(8.0)))
                .when(!(tiling.bottom || tiling.right), |d| d.rounded_br(px(8.0)))
                .shadow(vec![BoxShadow {
                    color: gpui::hsla(0.0, 0.0, 0.0, 0.35),
                    offset: point(px(0.0), px(1.0)),
                    blur_radius: SHADOW / 2.0,
                    spread_radius: px(0.0),
                    inset: false,
                }])
                // Pointer events inside the content are the app's, not the resize edges'.
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(content),
        )
        .into_any_element()
}

/// Which edge or corner of a floating window `pos` is on, if any (corners are a little wider
/// than the shadow so they are easy to grab).
pub fn resize_edge(
    pos: Point<Pixels>,
    shadow: Pixels,
    size: Size<Pixels>,
    tiling: Tiling,
) -> Option<ResizeEdge> {
    let corner = shadow * 1.5;
    let (x, y, w, h) = (pos.x, pos.y, size.width, size.height);
    let top = y < shadow && !tiling.top;
    let bottom = y > h - shadow && !tiling.bottom;
    let left = x < shadow && !tiling.left;
    let right = x > w - shadow && !tiling.right;
    let near_left = x < corner;
    let near_right = x > w - corner;
    let near_top = y < corner;
    let near_bottom = y > h - corner;
    Some(match () {
        _ if (top && near_left) || (left && near_top) => ResizeEdge::TopLeft,
        _ if (top && near_right) || (right && near_top) => ResizeEdge::TopRight,
        _ if (bottom && near_left) || (left && near_bottom) => ResizeEdge::BottomLeft,
        _ if (bottom && near_right) || (right && near_bottom) => ResizeEdge::BottomRight,
        _ if top => ResizeEdge::Top,
        _ if bottom => ResizeEdge::Bottom,
        _ if left => ResizeEdge::Left,
        _ if right => ResizeEdge::Right,
        _ => return None,
    })
}

fn cursor_for(edge: ResizeEdge) -> CursorStyle {
    match edge {
        ResizeEdge::Top | ResizeEdge::Bottom => CursorStyle::ResizeUpDown,
        ResizeEdge::Left | ResizeEdge::Right => CursorStyle::ResizeLeftRight,
        ResizeEdge::TopLeft | ResizeEdge::BottomRight => CursorStyle::ResizeUpLeftDownRight,
        ResizeEdge::TopRight | ResizeEdge::BottomLeft => CursorStyle::ResizeUpRightDownLeft,
    }
}
