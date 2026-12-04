//! An app icon made from a shape of the icon library: the shape in a colour,
//! on a tile (rounded like a phone's, or round) or on nothing, with one
//! colour or two running down it. Pure picture work.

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

impl Shape {
    pub const ALL: [Shape; 3] = [Shape::Squircle, Shape::Circle, Shape::None];

    pub fn name(self) -> &'static str {
        match self {
            Shape::None => "None",
            Shape::Squircle => "Rounded",
            Shape::Circle => "Circle",
        }
    }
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

/// The colours a glyph is drawn in: the shape's (none for a logo) and the
/// tile's top and bottom.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Colours {
    pub symbol: Option<[u8; 3]>,
    pub top: [u8; 3],
    pub bottom: [u8; 3],
}

fn luma(c: [u8; 3]) -> f32 {
    (0.2126 * c[0] as f32 + 0.7152 * c[1] as f32 + 0.0722 * c[2] as f32) / 255.0
}

fn spread(c: [u8; 3]) -> u8 {
    c.iter().max().unwrap_or(&0) - c.iter().min().unwrap_or(&0)
}

impl Glyph {
    /// A short stamp of everything that changes the picture.
    pub fn stamp(&self) -> String {
        let hex = |c: [u8; 3]| format!("{:02x}{:02x}{:02x}", c[0], c[1], c[2]);
        format!(
            "{}|{}|{}|{}|{:?}|{:03}",
            self.icon,
            hex(self.colour),
            hex(self.back),
            self.back2.map(hex).unwrap_or_default(),
            self.shape,
            (self.size * 100.0).round() as u32
        )
    }

    /// The colours as chosen (`dark` false) or for a dark desktop: a
    /// near-black tile with the shape in the tile's own colour, the way a
    /// phone's dark icons are; a shape with no tile is lightened if it
    /// would be lost on a dark background.
    pub fn colours(&self, dark: bool) -> Colours {
        let symbol = (!self.palette).then_some(self.colour);
        let bottom = self.back2.unwrap_or(self.back);
        if !dark {
            return Colours {
                symbol,
                top: self.back,
                bottom,
            };
        }
        if self.shape == Shape::None {
            return Colours {
                symbol: symbol.map(|c| if luma(c) < 0.35 { [235, 235, 240] } else { c }),
                top: self.back,
                bottom,
            };
        }
        // The tile's colour moves to the shape when the shape was plain
        // (white, black or grey) and the tile had a colour to give.
        let vivid = |c: [u8; 3]| spread(c) >= 40 && luma(c) > 0.18;
        let symbol = symbol.map(|c| {
            if spread(c) < 40 {
                if vivid(self.back) {
                    self.back
                } else {
                    [235, 235, 240]
                }
            } else if luma(c) < 0.3 {
                [235, 235, 240]
            } else {
                c
            }
        });
        Colours {
            symbol,
            top: [44, 44, 48],
            bottom: [22, 22, 25],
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

/// How much of the pixel at (`x`, `y`) of an `n`-pixel picture the tile
/// covers, 0 to 1.
fn cover(shape: Shape, x: u32, y: u32, n: u32) -> f32 {
    const SS: u32 = 3;
    // The tile leaves a thin margin, like the icons Windows draws.
    let half = n as f32 * 0.47;
    let c = n as f32 / 2.0;
    let mut hit = 0;
    for sy in 0..SS {
        for sx in 0..SS {
            let px = (x as f32 + (sx as f32 + 0.5) / SS as f32 - c) / half;
            let py = (y as f32 + (sy as f32 + 0.5) / SS as f32 - c) / half;
            let inside = match shape {
                Shape::None => false,
                Shape::Circle => px * px + py * py <= 1.0,
                // A superellipse: a phone icon's corners.
                Shape::Squircle => px.abs().powi(5) + py.abs().powi(5) <= 1.0,
            };
            hit += u32::from(inside);
        }
    }
    hit as f32 / (SS * SS) as f32
}

fn over(dst: &mut Rgba<u8>, src: Rgba<u8>) {
    let sa = src[3] as f32 / 255.0;
    let da = dst[3] as f32 / 255.0;
    let a = sa + da * (1.0 - sa);
    if a <= 0.0 {
        *dst = Rgba([0, 0, 0, 0]);
        return;
    }
    for i in 0..3 {
        let c = (src[i] as f32 * sa + dst[i] as f32 * da * (1.0 - sa)) / a;
        dst[i] = c.round().clamp(0.0, 255.0) as u8;
    }
    dst[3] = (a * 255.0).round() as u8;
}

/// The icon: `svg` drawn as `glyph` says, `px` pixels square. `dark` draws
/// it for a dark desktop.
pub fn picture(svg: &str, glyph: &Glyph, dark: bool, px: u32) -> Option<RgbaImage> {
    let colours = glyph.colours(dark);
    let mut out = RgbaImage::new(px, px);
    if glyph.shape != Shape::None {
        for y in 0..px {
            let t = y as f32 / (px.max(2) - 1) as f32;
            let mix = |i: usize| {
                let (a, b) = (colours.top[i] as f32, colours.bottom[i] as f32);
                (a + (b - a) * t).round() as u8
            };
            let row = [mix(0), mix(1), mix(2)];
            for x in 0..px {
                let a = cover(glyph.shape, x, y, px);
                if a > 0.0 {
                    out.put_pixel(
                        x,
                        y,
                        Rgba([row[0], row[1], row[2], (a * 255.0).round() as u8]),
                    );
                }
            }
        }
    }
    let room = if glyph.shape == Shape::None {
        px as f32
    } else {
        px as f32 * 0.94
    };
    let side = (room * glyph.size.clamp(0.3, 1.0)).round().max(1.0) as u32;
    let symbol = draw_svg(svg, colours.symbol, side)?;
    let off = (px.saturating_sub(side)) / 2;
    for (x, y, p) in symbol.enumerate_pixels() {
        if p[3] > 0 && x + off < px && y + off < px {
            over(out.get_pixel_mut(x + off, y + off), *p);
        }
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

    #[test]
    fn the_tile_has_clear_corners_and_the_shape_on_top() {
        let glyph = Glyph {
            icon: "mdi:home".into(),
            colour: [255, 255, 255],
            back: [10, 132, 255],
            ..Glyph::default()
        };
        let img = picture(HOME, &glyph, false, 128).unwrap();
        assert_eq!(img.get_pixel(0, 0)[3], 0, "a clear corner");
        let edge = img.get_pixel(64, 8);
        assert_eq!((edge[0], edge[1], edge[2], edge[3]), (10, 132, 255, 255));
        let mid = img.get_pixel(76, 84);
        assert_eq!((mid[0], mid[1], mid[2]), (255, 255, 255), "the shape");
        // A circle's corner region is clear where the rounded square's isn't.
        let round = picture(
            HOME,
            &Glyph {
                shape: Shape::Circle,
                ..glyph.clone()
            },
            false,
            128,
        )
        .unwrap();
        assert_eq!(round.get_pixel(18, 18)[3], 0);
        assert_eq!(img.get_pixel(18, 18)[3], 255);
    }

    #[test]
    fn two_colours_run_down_the_tile() {
        let glyph = Glyph {
            back: [255, 0, 0],
            back2: Some([0, 0, 255]),
            size: 0.3,
            ..Glyph::default()
        };
        let img = picture(HOME, &glyph, false, 128).unwrap();
        let (top, bottom) = (img.get_pixel(64, 6), img.get_pixel(64, 121));
        assert!(top[0] > 230 && top[2] < 25, "{top:?}");
        assert!(bottom[2] > 230 && bottom[0] < 25, "{bottom:?}");
    }

    #[test]
    fn no_tile_is_the_shape_alone() {
        let glyph = Glyph {
            shape: Shape::None,
            colour: [0, 200, 0],
            size: 1.0,
            ..Glyph::default()
        };
        let img = picture(HOME, &glyph, false, 96).unwrap();
        assert_eq!(img.get_pixel(1, 1)[3], 0);
        let p = img.get_pixel(60, 70);
        assert_eq!((p[0], p[1], p[2], p[3]), (0, 200, 0, 255));
    }

    #[test]
    fn dark_moves_the_tiles_colour_to_the_shape() {
        let glyph = Glyph {
            colour: [255, 255, 255],
            back: [88, 101, 242],
            ..Glyph::default()
        };
        let light = glyph.colours(false);
        assert_eq!(light.symbol, Some([255, 255, 255]));
        assert_eq!((light.top, light.bottom), ([88, 101, 242], [88, 101, 242]));
        let dark = glyph.colours(true);
        assert_eq!(dark.symbol, Some([88, 101, 242]));
        assert!(luma(dark.top) < 0.2 && luma(dark.bottom) < luma(dark.top));
        // A logo keeps its own colours on the dark tile.
        let logo = Glyph {
            palette: true,
            ..glyph.clone()
        };
        assert_eq!(logo.colours(true).symbol, None);
        // A black shape with no tile would vanish on a dark desktop.
        let bare = Glyph {
            shape: Shape::None,
            colour: [0, 0, 0],
            ..glyph
        };
        assert_eq!(bare.colours(true).symbol, Some([235, 235, 240]));
        assert_eq!(bare.colours(false).symbol, Some([0, 0, 0]));
    }

    #[test]
    fn the_stamp_changes_with_anything_that_changes_the_picture() {
        let a = Glyph::default();
        let mut stamps = vec![a.stamp()];
        stamps.push(
            Glyph {
                size: 0.7,
                ..a.clone()
            }
            .stamp(),
        );
        stamps.push(
            Glyph {
                back2: Some([1, 2, 3]),
                ..a.clone()
            }
            .stamp(),
        );
        stamps.push(
            Glyph {
                shape: Shape::Circle,
                ..a.clone()
            }
            .stamp(),
        );
        stamps.push(
            Glyph {
                colour: [0, 0, 0],
                ..a.clone()
            }
            .stamp(),
        );
        stamps.push(
            Glyph {
                icon: "mdi:home".into(),
                ..a
            }
            .stamp(),
        );
        let unique: std::collections::BTreeSet<_> = stamps.iter().collect();
        assert_eq!(unique.len(), stamps.len());
    }
}
