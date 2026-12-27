//! Genie effect: a window is sucked into its dock slot.
//!
//! The window is cut into horizontal strips. Two things happen, overlapping:
//! 1. its side edges bend into two S-curves that run from the window's top
//!    corners to the slot (`bend`);
//! 2. the whole image slides down between those curves and disappears into
//!    the slot (`slide`).
//!
//! A strip's width depends only on where it currently is on screen, so the
//! image narrows as it travels, like liquid through a funnel.
//!
//! [`shrunk`] is the other way, Windows 11's: the window shrinks toward its
//! button and fades (`04` S1.9).
//!
//! A port of Muelle 0.1.34's `crates/muelle-core/src/genie.rs` (MIT).

/// Screen rectangle by its edges.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Edges {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Genie {
    pub window: Edges,
    pub slot: Edges,
}

/// The edges finish bending at this fraction of the animation.
const BEND_END: f32 = 0.5;
/// The image starts sliding at this fraction.
const SLIDE_START: f32 = 0.15;

fn smoothstep(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

/// How small Windows 11 makes a window it minimises, measured (`04` S1.9).
pub const SHRUNK: f32 = 0.4;

/// Where Windows 11's minimise takes `window` going into `slot` (on a bar
/// along the bottom): at [`SHRUNK`] of its size over the slot's middle,
/// resting on the bar's edge; it is gone before it would cover the bar.
#[must_use]
pub fn shrunk(window: Edges, slot: Edges) -> Edges {
    let (w, h) = (
        (window.right - window.left) * SHRUNK,
        (window.bottom - window.top) * SHRUNK,
    );
    let x = (slot.left + slot.right) / 2.0;
    Edges {
        left: x - w / 2.0,
        top: slot.top - h,
        right: x + w / 2.0,
        bottom: slot.top,
    }
}

impl Genie {
    /// How far the side edges have bent toward the slot at time `t` (0..=1).
    #[must_use]
    pub fn bend(t: f32) -> f32 {
        smoothstep(t / BEND_END)
    }

    /// How far the image has slid into the slot at time `t` (0..=1).
    #[must_use]
    pub fn slide(t: f32) -> f32 {
        let x = ((t - SLIDE_START) / (1.0 - SLIDE_START)).clamp(0.0, 1.0);
        // Accelerating, like something being pulled in.
        x * x
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GENIE: Genie = Genie {
        window: Edges {
            left: 200.0,
            top: 100.0,
            right: 1000.0,
            bottom: 600.0,
        },
        slot: Edges {
            left: 1200.0,
            top: 1000.0,
            right: 1260.0,
            bottom: 1060.0,
        },
    };

    #[test]
    fn windows_minimise_leaves_the_window_small_above_its_button() {
        let to = shrunk(GENIE.window, GENIE.slot);
        assert!((to.right - to.left - 800.0 * SHRUNK).abs() < 1e-3);
        assert!((to.bottom - to.top - 500.0 * SHRUNK).abs() < 1e-3);
        assert!(((to.left + to.right) / 2.0 - 1230.0).abs() < 1e-3);
        assert!(
            (to.bottom - GENIE.slot.top).abs() < 1e-3,
            "on the bar, not over it"
        );
    }
}
