//! The icon pipeline (`07` P1.2): one way from any picture to an app's
//! icon.
//!
//! 1. The source (the app's own icon, a shape from the library, a
//!    picture of the user's) becomes a [`Canvas`]: linear light,
//!    premultiplied alpha.
//! 2. [`master`]: fitted into a [`MASTER`]-pixel square with Lanczos-3.
//! 3. [`style::render`]: coloured, set on its plate ([`plate`]) and
//!    made readable on it.
//! 4. [`ico::ladder`] and [`ico::ico`]: every size Windows asks for in one
//!    `.ico`, and [`ico::png`] for the VANTA bar.
//!
//! Filtering and laying over each other happen only in linear light on
//! premultiplied pixels, so no edge picks up the colour of the clear
//! pixels beside it (0.1.0 worked in sRGB on straight alpha: the "leak").

pub mod canvas;
pub mod colour;
pub mod edit;
pub mod ico;
pub mod looks;
pub mod plate;
pub mod style;

#[cfg(test)]
mod tests;

pub use canvas::Canvas;
pub use plate::{Border, Fill, Glass, Plate};
pub use style::{GlyphColour, Style};

/// The master's side, pixels.
pub const MASTER: u32 = 1024;

/// `source` fitted into the master's square, centred, its shape kept.
#[must_use]
pub fn master(source: &Canvas) -> Canvas {
    source.fitted(MASTER)
}

/// An SVG drawn to fit a `side`-pixel square, centred, its shape kept;
/// `None` when it is not a picture that can be drawn.
#[must_use]
pub fn svg(text: &str, side: u32) -> Option<Canvas> {
    use resvg::{tiny_skia, usvg};
    if side == 0 {
        return None;
    }
    let tree = usvg::Tree::from_str(text, &usvg::Options::default()).ok()?;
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
    // tiny-skia keeps sRGB premultiplied, as the shell does, in RGBA order.
    let mut bgra = pixmap.take();
    for p in bgra.as_chunks_mut::<4>().0 {
        p.swap(0, 2);
    }
    Canvas::from_bgra8_premultiplied(side, side, &bgra)
}
