//! Where text's ink reaches on the surface it is drawn into.
//!
//! A surface keeps nothing past its edges, and glyphs can reach past the
//! box their text is laid out in (an Arabic letter's dots under the line,
//! the marks over it, the first letter's stroke past its start). While a
//! surface is painted, every text drawn into it says where its ink reaches
//! (its layout's box with DirectWrite's overhang metrics, through the
//! drawing's transform): a [`Drawing`](crate::widgets::Drawing) grows its
//! surface past its frame to hold it, as Windows' own text is not clipped
//! by its element's box.
//!
//! The render tests (`02` §12: no text clipped at 85, 100 and 150 % in
//! either language) watch a thread ([`watch`]): every text it draws is
//! noted ([`Drawn`]), whether it was cut (an ellipsis drawn in it, or lines
//! of it left out) and where its ink is against its surface.

use std::cell::{Cell, RefCell};

use windows_numerics::Matrix3x2;

use crate::layout::{Rect, Size};

thread_local! {
    static WATCH: RefCell<Option<Vec<Drawn>>> = const { RefCell::new(None) };
    static PAINTING: RefCell<Option<Painting>> = const { RefCell::new(None) };
    static NOTING: Cell<bool> = const { Cell::new(false) };
}

/// The surface being painted.
struct Painting {
    /// Its top-left corner in the drawing's space, DIPs.
    at: (f32, f32),
    room: Size,
    scrolls: bool,
    /// Where the ink of the texts drawn so far reaches, from its top-left.
    reach: Option<Rect>,
}

/// A text drawn while the thread watched.
#[derive(Clone, Debug, PartialEq)]
pub struct Drawn {
    pub text: String,
    /// An ellipsis was drawn in it, or lines of it were left out.
    pub cut: bool,
    /// Where its ink reaches, DIPs from its surface's top-left corner.
    pub ink: Rect,
    /// Its surface's size, DIPs (whole pixels).
    pub room: Size,
    /// It scrolls in its surface (a field's text): what passes the
    /// surface's sides is out of view, not clipped.
    pub scrolls: bool,
}

impl Drawn {
    /// Cut, or its ink reaches more than a pixel past its surface at
    /// `scale` (pixels a DIP): what of it is there is not seen.
    pub fn clipped(&self, scale: f32) -> bool {
        let px = 1.0 / scale;
        let (i, r) = (self.ink, self.room);
        let across = !self.scrolls && (i.x < -px || i.x + i.w > r.w + px);
        self.cut || across || i.y < -px || i.y + i.h > r.h + px
    }
}

/// Notes every text this thread draws from now (`true`), or no longer.
pub fn watch(on: bool) {
    WATCH.with(|w| *w.borrow_mut() = on.then(Vec::new));
}

/// The texts noted since the last call.
pub fn take() -> Vec<Drawn> {
    WATCH.with(|w| {
        w.borrow_mut()
            .as_mut()
            .map(std::mem::take)
            .unwrap_or_default()
    })
}

fn watching() -> bool {
    WATCH.with(|w| w.borrow().is_some())
}

/// A surface `room` big is painted from now, with its top-left corner at
/// `at` of the drawing's space.
pub(crate) fn painting(at: (f32, f32), room: Size, scrolls: bool) {
    PAINTING.with(|p| {
        *p.borrow_mut() = Some(Painting {
            at,
            room,
            scrolls,
            reach: None,
        })
    });
}

/// The surface is painted: where its texts' ink reaches, from its top-left
/// corner (none: no text).
pub(crate) fn painted() -> Option<Rect> {
    PAINTING.with(|p| p.borrow_mut().take().and_then(|p| p.reach))
}

/// A surface is being painted: its texts say where their ink reaches.
pub(crate) fn noting() -> bool {
    PAINTING.with(|p| p.borrow().is_some()) && !NOTING.with(Cell::get)
}

/// A text was drawn: `ink` in its drawing's space before `transform`;
/// `cut` says whether it was cut, asked only while a test watches.
pub(crate) fn note(text: &str, cut: impl FnOnce() -> bool, ink: Rect, transform: &Matrix3x2) {
    let t = transform;
    let corners = [
        (ink.x, ink.y),
        (ink.x + ink.w, ink.y),
        (ink.x, ink.y + ink.h),
        (ink.x + ink.w, ink.y + ink.h),
    ]
    .map(|(x, y)| (t.M11 * x + t.M21 * y + t.M31, t.M12 * x + t.M22 * y + t.M32));
    let left = corners.iter().map(|c| c.0).fold(f32::INFINITY, f32::min);
    let top = corners.iter().map(|c| c.1).fold(f32::INFINITY, f32::min);
    let right = corners
        .iter()
        .map(|c| c.0)
        .fold(f32::NEG_INFINITY, f32::max);
    let bottom = corners
        .iter()
        .map(|c| c.1)
        .fold(f32::NEG_INFINITY, f32::max);
    let Some((ink, room, scrolls)) = PAINTING.with(|p| {
        let mut p = p.borrow_mut();
        let p = p.as_mut()?;
        let ink = Rect::new(left - p.at.0, top - p.at.1, right - left, bottom - top);
        p.reach = Some(match p.reach {
            Some(r) => union(r, ink),
            None => ink,
        });
        Some((ink, p.room, p.scrolls))
    }) else {
        return;
    };
    if watching() {
        // Reading whether it was cut draws it again, through a recorder.
        NOTING.with(|n| n.set(true));
        let cut = cut();
        NOTING.with(|n| n.set(false));
        let drawn = Drawn {
            text: text.to_owned(),
            cut,
            ink,
            room,
            scrolls,
        };
        WATCH.with(|w| {
            if let Some(all) = w.borrow_mut().as_mut() {
                all.push(drawn);
            }
        });
    }
}

fn union(a: Rect, b: Rect) -> Rect {
    let (x, y) = (a.x.min(b.x), a.y.min(b.y));
    let right = (a.x + a.w).max(b.x + b.w);
    let bottom = (a.y + a.h).max(b.y + b.h);
    Rect::new(x, y, right - x, bottom - y)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn drawn(ink: Rect, cut: bool, scrolls: bool) -> Drawn {
        Drawn {
            text: String::new(),
            cut,
            ink,
            room: Size::new(100.0, 20.0),
            scrolls,
        }
    }

    #[test]
    fn clipped_is_cut_or_more_than_a_pixel_past_the_surface() {
        let r = Rect::new;
        assert!(!drawn(r(0.0, 0.0, 100.0, 20.0), false, false).clipped(1.0));
        assert!(!drawn(r(-0.5, 0.0, 100.9, 20.0), false, false).clipped(1.0));
        assert!(drawn(r(0.0, 0.0, 100.0, 20.0), true, false).clipped(1.0));
        assert!(drawn(r(0.0, -1.5, 100.0, 20.0), false, false).clipped(1.0));
        assert!(drawn(r(0.0, 0.0, 101.6, 20.0), false, false).clipped(1.0));
        // A pixel is less of a DIP at 150 %.
        assert!(drawn(r(0.0, 0.0, 100.8, 20.0), false, false).clipped(1.5));
        // Text that scrolls goes out of view at the sides, not below.
        assert!(!drawn(r(-30.0, 0.0, 200.0, 20.0), false, true).clipped(1.0));
        assert!(drawn(r(-30.0, 0.0, 200.0, 22.0), false, true).clipped(1.0));
    }

    #[test]
    fn a_text_is_noted_where_it_is_on_its_surface() {
        watch(true);
        let moved = Matrix3x2 {
            M11: 1.0,
            M22: 1.0,
            M31: 30.0,
            M32: 40.0,
            ..Default::default()
        };
        painting((30.0, 40.0), Size::new(100.0, 20.0), false);
        note("a", || false, Rect::new(2.0, 3.0, 10.0, 12.0), &moved);
        note("b", || true, Rect::new(-4.0, 1.0, 10.0, 12.0), &moved);
        let reach = painted();
        note("c", || false, Rect::new(2.0, 3.0, 10.0, 12.0), &moved);
        let all = take();
        watch(false);
        assert_eq!(all.len(), 2, "only while a surface is painted");
        assert_eq!(all[0].ink, Rect::new(2.0, 3.0, 10.0, 12.0));
        assert!(all[1].cut);
        assert_eq!(reach, Some(Rect::new(-4.0, 1.0, 16.0, 14.0)));
    }
}
