//! The Grafit look: palette and the one shape every shell surface is built from.

use orbclient::{Color, Renderer};

pub const BAR_COLOR: Color = Color::rgb(0x26, 0x2C, 0x37);
pub const BAR_HIGHLIGHT_COLOR: Color = Color::rgb(0x3B, 0x45, 0x56);
pub const TEXT_COLOR: Color = Color::rgb(0xEE, 0xF1, 0xF6);
pub const TEXT_HIGHLIGHT_COLOR: Color = ACCENT;
pub const MUTED: Color = Color::rgb(0xB2, 0xBB, 0xC9);
pub const ACCENT: Color = Color::rgb(0xEA, 0xB1, 0x5C);
pub const LINE: Color = Color::rgb(0x41, 0x4B, 0x5B);

/// How much of pixel `(x, y)` lies inside a `w` x `h` rounded rectangle, 0 to 1.
fn coverage(x: i32, y: i32, w: i32, h: i32, radius: f32) -> f32 {
    let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
    let dx = (radius - px).max(px - (w as f32 - radius)).max(0.0);
    let dy = (radius - py).max(py - (h as f32 - radius)).max(0.0);
    (radius - dx.hypot(dy) + 0.5).clamp(0.0, 1.0)
}

/// Fill an anti-aliased rounded rectangle.
///
/// orbital composites straight (not premultiplied) alpha, so an edge pixel over a
/// fully transparent one keeps its colour and carries the coverage as alpha; over
/// anything already painted it is mixed in, and the result stays opaque.
/// orbclient's own `rounded_rect` does neither, which leaves dark, jagged corners.
pub fn round_rect<R: Renderer>(
    target: &mut R,
    (x, y): (i32, i32),
    (w, h): (i32, i32),
    radius: i32,
    color: Color,
) {
    let (tw, th) = (target.width() as i32, target.height() as i32);
    let radius = radius.min(w / 2).min(h / 2).max(0) as f32;
    let data = target.data_mut();
    for py in y.max(0)..(y + h).min(th) {
        for px in x.max(0)..(x + w).min(tw) {
            let cover = coverage(px - x, py - y, w, h, radius);
            if cover <= 0.0 {
                continue;
            }
            let Some(pixel) = data.get_mut((py * tw + px) as usize) else {
                return;
            };
            *pixel = if cover >= 1.0 {
                color
            } else if pixel.a() == 0 {
                Color::rgba(color.r(), color.g(), color.b(), (cover * 255.0) as u8)
            } else {
                let mix = |under: u8, over: u8| {
                    (under as f32 + (over as f32 - under as f32) * cover).round() as u8
                };
                Color::rgba(
                    mix(pixel.r(), color.r()),
                    mix(pixel.g(), color.g()),
                    mix(pixel.b(), color.b()),
                    pixel.a().max((cover * 255.0) as u8),
                )
            };
        }
    }
}

/// A panel: the bar colour with a one-pixel outline.
pub fn panel<R: Renderer>(target: &mut R, at: (i32, i32), size: (i32, i32), radius: i32) {
    round_rect(target, at, size, radius, LINE);
    round_rect(
        target,
        (at.0 + 1, at.1 + 1),
        (size.0 - 2, size.1 - 2),
        radius - 1,
        BAR_COLOR,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use orbclient::image::Image;

    #[test]
    fn corners_are_empty_and_the_middle_is_full() {
        assert_eq!(coverage(0, 0, 40, 40, 12.0), 0.0);
        assert_eq!(coverage(39, 39, 40, 40, 12.0), 0.0);
        assert_eq!(coverage(20, 20, 40, 40, 12.0), 1.0);
        assert_eq!(coverage(20, 0, 40, 40, 12.0), 1.0);
    }

    #[test]
    fn edges_keep_their_colour_over_transparency() {
        let mut image = Image::from_color(40, 40, Color::rgba(0, 0, 0, 0));
        round_rect(&mut image, (0, 0), (40, 40), 12, ACCENT);
        let edge: Vec<_> = image
            .data()
            .iter()
            .filter(|c| c.a() > 0 && c.a() < 255)
            .collect();
        assert!(!edge.is_empty());
        assert!(edge
            .iter()
            .all(|c| c.r() == ACCENT.r() && c.b() == ACCENT.b()));
    }

    #[test]
    fn painting_past_the_edge_is_clipped() {
        let mut image = Image::from_color(10, 10, BAR_COLOR);
        round_rect(&mut image, (-5, -5), (40, 40), 4, ACCENT);
        assert!(image.data().iter().all(|c| c.a() == 255));
    }
}
