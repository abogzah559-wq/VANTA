//! Shapes of the icon library: a picture drawn from its SVG, and the way
//! 0.1.0 kept one as an app's icon (`desktop_icons`).

use image::{Rgba, RgbaImage};
use serde::{Deserialize, Serialize};

/// The tile behind the shape.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Shape {
    /// No tile: the shape alone.
    None,
    /// A square with a phone icon's continuous corners.
    #[default]
    Squircle,
    Circle,
}

/// A shape from the library and how it is drawn.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Glyph {
    /// `prefix:name` in the library.
    pub icon: String,
    /// It carries its own colours (a logo): `colour` is not used.
    pub palette: bool,
    /// The shape's colour.
    pub colour: [u8; 3],
    /// The tile's colour; with `back2`, the colour at its top.
    pub back: [u8; 3],
    /// The colour at the tile's bottom, for two colours running down it.
    pub back2: Option<[u8; 3]>,
    pub shape: Shape,
    /// How much of the tile the shape takes, 0.3 to 1.
    pub size: f32,
}

impl Default for Glyph {
    fn default() -> Self {
        Glyph {
            icon: String::new(),
            palette: false,
            colour: [255, 255, 255],
            back: [88, 101, 242],
            back2: None,
            shape: Shape::Squircle,
            size: 0.6,
        }
    }
}

/// The SVG with `colour` wherever it says "the current colour".
fn tinted(svg: &str, colour: Option<[u8; 3]>) -> String {
    match colour {
        Some([r, g, b]) => svg.replace("currentColor", &format!("#{r:02x}{g:02x}{b:02x}")),
        None => svg.to_owned(),
    }
}

/// The SVG drawn to fit a square of `side` pixels, centred, its own shape
/// kept. `None` when it isn't a picture that can be drawn.
pub fn draw_svg(svg: &str, colour: Option<[u8; 3]>, side: u32) -> Option<RgbaImage> {
    use resvg::{tiny_skia, usvg};
    if side == 0 {
        return None;
    }
    let tree = usvg::Tree::from_str(&tinted(svg, colour), &usvg::Options::default()).ok()?;
    let size = tree.size();
    let (w, h) = (size.width(), size.height());
    if !(w > 0.0 && h > 0.0) {
        return None;
    }
    let k = side as f32 / w.max(h);
    let (dx, dy) = ((side as f32 - w * k) / 2.0, (side as f32 - h * k) / 2.0);
    let mut pixmap = tiny_skia::Pixmap::new(side, side)?;
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(k, k).post_translate(dx, dy),
        &mut pixmap.as_mut(),
    );
    let mut out = RgbaImage::new(side, side);
    for (px, p) in out.pixels_mut().zip(pixmap.pixels()) {
        let c = p.demultiply();
        *px = Rgba([c.red(), c.green(), c.blue(), c.alpha()]);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOME: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="1em" height="1em" viewBox="0 0 24 24"><path fill="currentColor" d="M10 20v-6h4v6h5v-8h3L12 3L2 12h3v8z"/></svg>"#;
    const WIDE: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="2em" height="1em" viewBox="0 0 200 100"><rect width="200" height="100" fill="#5865f2"/></svg>"##;

    #[test]
    fn a_shape_is_drawn_in_the_colour_chosen() {
        let img = draw_svg(HOME, Some([255, 0, 0]), 96).unwrap();
        // Inside the house's body.
        let p = img.get_pixel(60, 70);
        assert_eq!((p[0], p[1], p[2], p[3]), (255, 0, 0, 255));
        // The corner is empty.
        assert_eq!(img.get_pixel(1, 1)[3], 0);
    }

    #[test]
    fn a_wide_shape_keeps_its_shape_and_sits_in_the_middle() {
        let img = draw_svg(WIDE, None, 100).unwrap();
        assert_eq!(img.get_pixel(50, 5)[3], 0, "empty above");
        assert_eq!(img.get_pixel(50, 95)[3], 0, "empty below");
        let p = img.get_pixel(50, 50);
        assert_eq!((p[0], p[1], p[2], p[3]), (0x58, 0x65, 0xf2, 255));
    }

    #[test]
    fn what_is_not_a_picture_is_not_drawn() {
        assert!(draw_svg("<html>404</html>", None, 64).is_none());
        assert!(draw_svg(HOME, None, 0).is_none());
    }
}
