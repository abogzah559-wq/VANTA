//! A part of a screen chosen by hand: what a drag, an edge and the arrow
//! keys make of it, in the screen's pixels. [`crate::widgets::region`]
//! draws it.

/// A rectangle in a screen's pixels: left, top, width, height.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Region {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Region {
    pub const fn new(x: i32, y: i32, w: i32, h: i32) -> Self {
        Self { x, y, w, h }
    }

    /// Whether `at` is in it.
    pub fn holds(&self, at: (i32, i32)) -> bool {
        (self.x..self.x + self.w).contains(&at.0) && (self.y..self.y + self.h).contains(&at.1)
    }
}

/// Where a region may be.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Bounds {
    /// The screen's size.
    pub w: i32,
    pub h: i32,
    /// The least a side of it may measure.
    pub least: i32,
}

impl Bounds {
    /// `r` as far as it is in the screen and large enough; none when it is
    /// not.
    pub fn take(&self, r: Region) -> Option<Region> {
        let (left, top) = (r.x.max(0), r.y.max(0));
        let w = (r.x.saturating_add(r.w)).min(self.w) - left;
        let h = (r.y.saturating_add(r.h)).min(self.h) - top;
        let kept = Region::new(left, top, w & !1, h & !1);
        (kept.w >= self.least.min(self.w & !1) && kept.h >= self.least.min(self.h & !1))
            .then_some(kept)
    }

    /// Half the screen across and down, in its middle: where a region
    /// starts from the keyboard.
    pub fn middle(&self) -> Region {
        let side = |most: i32| ((most / 2).max(self.least.min(most))) & !1;
        let (w, h) = (side(self.w), side(self.h));
        Region::new((self.w - w) / 2, (self.h - h) / 2, w, h)
    }
}

/// What a drag has hold of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Grab {
    /// Nothing there yet: a new one is drawn from here.
    New,
    /// The region itself: it moves.
    Whole,
    /// An edge or a corner: -1 the left or upper one, 1 the right or lower
    /// one, 0 neither.
    Edge(i8, i8),
}

/// What is under the pointer, `reach` pixels round each edge being the
/// edge.
pub fn grab_at(region: Option<Region>, at: (i32, i32), reach: i32) -> Grab {
    let Some(a) = region else {
        return Grab::New;
    };
    let (right, bottom) = (a.x + a.w, a.y + a.h);
    if at.0 < a.x - reach || at.0 > right + reach || at.1 < a.y - reach || at.1 > bottom + reach {
        return Grab::New;
    }
    // Of a narrow region the nearer edge.
    let side = |p: i32, low: i32, high: i32| -> i8 {
        let (to_low, to_high) = ((p - low).abs(), (p - high).abs());
        if to_low.min(to_high) > reach {
            0
        } else if to_low <= to_high {
            -1
        } else {
            1
        }
    };
    match (side(at.0, a.x, right), side(at.1, a.y, bottom)) {
        (0, 0) => Grab::Whole,
        (h, v) => Grab::Edge(h, v),
    }
}

/// One direction of a region: its start and its length.
type Span = (i32, i32);

/// A span from `a` to `b` in either order, inside `0..most`, at least
/// `least` long and even: it grows away from `a`, the end that stays,
/// and back over it only where the screen ends. `back`: towards the start.
fn span(a: i32, b: i32, back: bool, (most, least): (i32, i32)) -> Span {
    let least = least.min(most);
    let a = a.clamp(0, most);
    let b = b.clamp(0, most);
    let len = ((b - a).abs().max(least) + 1) & !1;
    let len = if len > most { most & !1 } else { len };
    let start = if back { a - len } else { a };
    (start.clamp(0, most - len), len)
}

/// The region after a drag that began at `from` with `grab` on `before`, the
/// pointer now at `to`.
pub fn dragged(
    before: Option<Region>,
    grab: Grab,
    from: (i32, i32),
    to: (i32, i32),
    bounds: Bounds,
) -> Region {
    let (across, down) = ((bounds.w, bounds.least), (bounds.h, bounds.least));
    let before = match (grab, before) {
        (Grab::New, _) | (_, None) => {
            let ((x, w), (y, h)) = (
                span(from.0, to.0, to.0 < from.0, across),
                span(from.1, to.1, to.1 < from.1, down),
            );
            return Region::new(x, y, w, h);
        }
        (_, Some(b)) => b,
    };
    let moved = (to.0 - from.0, to.1 - from.1);
    let (w, h) = (before.w, before.h);
    match grab {
        Grab::Edge(h_side, v_side) => {
            let one = |side: i8, start: i32, len: i32, by: i32, most: (i32, i32)| match side {
                -1 => span(start + len, (start + by).min(start + len), true, most),
                1 => span(start, (start + len + by).max(start), false, most),
                _ => (start, len),
            };
            let (x, w) = one(h_side, before.x, w, moved.0, across);
            let (y, h) = one(v_side, before.y, h, moved.1, down);
            Region::new(x, y, w, h)
        }
        _ => Region::new(
            (before.x + moved.0).clamp(0, (bounds.w - w).max(0)),
            (before.y + moved.1).clamp(0, (bounds.h - h).max(0)),
            before.w,
            before.h,
        ),
    }
}

/// The region after an arrow key: moved by `by`, or with `grow` its right
/// and lower edges moved.
pub fn nudged(region: Region, by: (i32, i32), grow: bool, bounds: Bounds) -> Region {
    let grab = if grow {
        Grab::Edge(i8::from(by.0 != 0), i8::from(by.1 != 0))
    } else {
        Grab::Whole
    };
    // Sides are even: a step of one would be rounded away.
    let by = if grow { (by.0 * 2, by.1 * 2) } else { by };
    dragged(Some(region), grab, (0, 0), by, bounds)
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    const LEAST: i32 = 128;
    const SCREEN: Bounds = Bounds {
        w: 1920,
        h: 1080,
        least: LEAST,
    };
    const PART: Region = Region {
        x: 400,
        y: 300,
        w: 800,
        h: 450,
    };

    #[test]
    fn a_drag_over_nothing_draws_a_part_either_way() {
        let there = Region::new(100, 200, 500, 300);
        assert_eq!(
            dragged(None, Grab::New, (100, 200), (600, 500), SCREEN),
            there
        );
        assert_eq!(
            dragged(None, Grab::New, (600, 500), (100, 200), SCREEN),
            there
        );
        // Drawn anew over the one there was.
        assert_eq!(
            dragged(Some(PART), Grab::New, (100, 200), (600, 500), SCREEN),
            there
        );
    }

    #[test]
    fn a_small_one_is_as_small_as_a_video_may_be_and_grows_into_the_screen() {
        let a = dragged(None, Grab::New, (100, 100), (105, 103), SCREEN);
        assert_eq!(a, Region::new(100, 100, LEAST, LEAST));
        let a = dragged(None, Grab::New, (1919, 1079), (1919, 1079), SCREEN);
        assert_eq!(a, Region::new(1792, 952, LEAST, LEAST));
    }

    #[test]
    fn the_pointer_has_hold_of_what_is_under_it() {
        let at = |x, y| grab_at(Some(PART), (x, y), 8);
        assert_eq!(at(800, 500), Grab::Whole);
        assert_eq!(at(400, 500), Grab::Edge(-1, 0));
        assert_eq!(at(1206, 500), Grab::Edge(1, 0));
        assert_eq!(at(800, 295), Grab::Edge(0, -1));
        assert_eq!(at(1200, 750), Grab::Edge(1, 1));
        assert_eq!(at(396, 755), Grab::Edge(-1, 1));
        assert_eq!(at(380, 500), Grab::New);
        assert_eq!(at(800, 900), Grab::New);
        assert_eq!(grab_at(None, (800, 500), 8), Grab::New);
    }

    #[test]
    fn an_edge_moves_alone_and_the_part_moves_whole() {
        let drag = |grab, by| dragged(Some(PART), grab, (1000, 500), (1000 + by, 500 + by), SCREEN);
        assert_eq!(drag(Grab::Edge(1, 0), 100), Region::new(400, 300, 900, 450));
        assert_eq!(
            drag(Grab::Edge(-1, -1), -100),
            Region::new(300, 200, 900, 550)
        );
        // Past the other edge it stops at the least, that edge where it was.
        assert_eq!(
            drag(Grab::Edge(-1, 0), 5000),
            Region::new(1072, 300, LEAST, 450)
        );
        assert_eq!(drag(Grab::Whole, 50), Region::new(450, 350, 800, 450));
        // The screen's end stops it, its size kept.
        assert_eq!(drag(Grab::Whole, 5000), Region::new(1120, 630, 800, 450));
        assert_eq!(drag(Grab::Whole, -5000), Region::new(0, 0, 800, 450));
    }

    #[test]
    fn the_arrow_keys_move_it_and_change_its_size() {
        assert_eq!(
            nudged(PART, (-1, 0), false, SCREEN),
            Region::new(399, 300, 800, 450)
        );
        assert_eq!(
            nudged(PART, (0, 10), true, SCREEN),
            Region::new(400, 300, 800, 470)
        );
        assert_eq!(
            nudged(PART, (-1, 0), true, SCREEN),
            Region::new(400, 300, 798, 450)
        );
    }

    #[test]
    fn one_kept_from_before_is_taken_only_where_it_still_fits() {
        assert_eq!(SCREEN.take(PART), Some(PART));
        // The screen is smaller now: what is left of it, or nothing.
        let small = Bounds {
            w: 1000,
            h: 700,
            least: LEAST,
        };
        assert_eq!(small.take(PART), Some(Region::new(400, 300, 600, 400)));
        assert_eq!(small.take(Region::new(900, 100, 400, 400)), None);
        assert_eq!(SCREEN.take(Region::new(3000, 0, 400, 400)), None);
        assert_eq!(SCREEN.middle(), Region::new(480, 270, 960, 540));
        assert!(PART.holds((400, 300)) && !PART.holds((1200, 300)));
    }

    proptest! {
        #[test]
        fn whatever_is_dragged_the_part_is_one_a_video_can_have(
            sw in 200i32..5000, sh in 200i32..3000,
            x in -100i32..5000, y in -100i32..3000,
            w in 128i32..3000, h in 128i32..3000,
            fx in -50i32..5050, fy in -50i32..3050,
            tx in -9000i32..9000, ty in -9000i32..9000,
            across in -1i8..=1, down in -1i8..=1, new: bool,
        ) {
            let grab = match (new, across, down) {
                (true, ..) => Grab::New,
                (_, 0, 0) => Grab::Whole,
                (_, a, d) => Grab::Edge(a, d),
            };
            let screen = Bounds { w: sw, h: sh, least: LEAST };
            // One that was drawn on this screen.
            let part = dragged(None, Grab::New, (x, y), (x + w, y + h), screen);
            let a = dragged(Some(part), grab, (fx, fy), (tx, ty), screen);
            prop_assert!(a.w >= LEAST && a.h >= LEAST);
            prop_assert!(a.w % 2 == 0 && a.h % 2 == 0, "{a:?}");
            prop_assert!(a.x >= 0 && a.y >= 0);
            prop_assert!(a.x + a.w <= sw && a.y + a.h <= sh, "{a:?}");
            prop_assert_eq!(screen.take(a), Some(a));
        }
    }
}
