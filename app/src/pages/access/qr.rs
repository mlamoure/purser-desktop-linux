//! Connect a device's QR code (the web's `QrCode`, server #1332): the `purser://connect` link
//! encoded in the app and painted as squares, so nothing leaves the app to draw it.
use gpui::{Bounds, Div, Role, Stateful, Window, canvas, div, fill, point, prelude::*, px, size};
use qrcode::{Color, EcLevel, QrCode};

/// The modules of `text` at error correction M, row by row, with a quiet zone of `border`
/// modules (the web's `encode(text, { ecc: "M", border: 2 })`). `None` for a text too long.
pub fn modules(text: &str, border: usize) -> Option<(usize, Vec<bool>)> {
    let code = QrCode::with_error_correction_level(text.as_bytes(), EcLevel::M).ok()?;
    let width = code.width();
    let colors = code.to_colors();
    let side = width + 2 * border;
    let mut out = vec![false; side * side];
    for y in 0..width {
        for x in 0..width {
            out[(y + border) * side + x + border] = colors[y * width + x] == Color::Dark;
        }
    }
    Some((side, out))
}

/// The code as an element `edge` pixels square, named for assistive technology. Dark modules on
/// a light square in every theme, as phone cameras read best (the web's qr-* tokens are black
/// and white too): the code's own medium, not a theme colour.
pub fn element(text: &str, label: &str, edge: f32) -> Option<Stateful<Div>> {
    let (side, dark) = modules(text, 2)?;
    let painter = canvas(
        |_, _, _| {},
        move |bounds: Bounds<gpui::Pixels>, _, window: &mut Window, _| {
            let unit = f32::from(bounds.size.width) / side as f32;
            window.paint_quad(fill(bounds, gpui::white()));
            for (ix, on) in dark.iter().enumerate() {
                if *on {
                    let (x, y) = ((ix % side) as f32, (ix / side) as f32);
                    // Each square a hair larger, so no seam shows between neighbours.
                    window.paint_quad(fill(
                        Bounds::new(
                            bounds.origin + point(px(x * unit), px(y * unit)),
                            size(px(unit + 0.5), px(unit + 0.5)),
                        ),
                        gpui::black(),
                    ));
                }
            }
        },
    )
    .size_full();
    Some(
        div()
            .id("connect-qr")
            .role(Role::Image)
            .aria_label(label.to_string())
            .flex_shrink_0()
            .w(px(edge))
            .h(px(edge))
            .rounded_md()
            .overflow_hidden()
            .child(painter),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_connect_link_fits_with_its_quiet_zone() {
        let link = "purser://connect?url=https%3A%2F%2Fpurser.example.com%3A8443&ca=sha256%3A0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
        let (side, dark) = modules(link, 2).unwrap();
        assert_eq!(dark.len(), side * side);
        // The quiet zone is light; the top-left finder's corner is dark.
        assert!(!dark[0] && !dark[side + 1]);
        assert!(dark[2 * side + 2]);
    }
}
