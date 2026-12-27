//! How the bar's apps move (`04` S1.9): as Windows 11's taskbar moves them
//! by default, measured on the laptop (`_dev/research/S1.9-motion.md`), and
//! the dock's hops when the look asks for them.
//!
//! - A press shrinks the icon, not its plate, to [`PRESSED`] (`m.snap`).
//! - An app asking for attention lights a plate behind it that pulses
//!   ([`pulse_frames`]) and then stays lit until its window comes forward.
//! - With the look's bounce on, an app hops while it opens and when it
//!   asks for attention: Muelle's `crates/muelle-core/src/bounce.rs` and
//!   `apps/dock/src/app/feedback.rs` (MIT), hops of `h · |sin(π t / 0.7)|`.
//!
//! The icon's press and hop are two numbers of a property set that one
//! expression turns into the icon's transform, so the compositor runs them
//! (and the magnifying band keeps the icon's scale). Nothing moves with
//! reduced motion (`02` §5).

use std::cell::Cell;
use std::f32::consts::PI;
use std::rc::Rc;
use std::time::Instant;

use vanta_ui::motion::Motion;
use vanta_ui::tokens::motion::SNAP;
use windows::core::{h, Interface, Result};
use windows::UI::Composition::{
    AnimationIterationBehavior, CompositionPropertySet, ScalarKeyFrameAnimation, Visual,
};

/// The icon's size while pressed: Windows 11's (40 → 32 pixels at 125 %).
pub const PRESSED: f32 = 0.8;

/// Windows 11's attention pulse, seconds: the plate rises, holds, fades
/// and rests.
pub const PULSE: [f32; 4] = [0.17, 0.67, 0.5, 0.33];
/// Pulses before the plate stays lit. Windows pulses as often as the app
/// flashed its window, which the bar does not learn: Muelle's three hops
/// for attention.
pub const PULSES: u32 = 3;

/// A hop, seconds (Muelle's `HOP_SECONDS`).
pub const HOP: f32 = 0.7;
/// How high a hop lifts the icon: a share of its size (Muelle's
/// `BOUNCE_HEIGHT`), within the bar.
pub const HOP_HEIGHT: f32 = 0.5;
/// An app being opened hops until its window shows, at most this long
/// (Muelle's `LAUNCH_BOUNCE_LIMIT`), seconds.
pub const OPENING_LIMIT: f32 = 10.0;
/// Hops for an app asking for attention (Muelle's `ATTENTION_HOPS`).
pub const ATTENTION_HOPS: u32 = 3;
/// A hop for an app opened elsewhere, when its first window shows
/// (Muelle's `EXTERNAL_LAUNCH_HOPS`).
pub const ELSEWHERE_HOPS: u32 = 1;
/// Samples of a hop given to the compositor, which joins them in straight
/// lines at the display's refresh.
const HOP_FRAMES: u32 = 24;

/// How high the icon is lifted `t` seconds into hopping, `height` at most.
pub fn lift(t: f32, height: f32) -> f32 {
    height * (PI * t / HOP).sin().abs()
}

/// When a hopping icon that is told to stop at `t` seconds lands: at the
/// end of the hop it is in, after one hop at least (Muelle's
/// `end_of_hop`).
pub fn end_of_hop(t: f32) -> f32 {
    (t / HOP).ceil().max(1.0) * HOP
}

/// How high a hop goes for an `icon` in a bar `depth` deep: half the icon,
/// but never out of the bar (as nothing leaves its depth when it grows,
/// S1.8).
pub fn hop_height(icon: f32, depth: f32) -> f32 {
    (HOP_HEIGHT * icon).min(((depth - icon) / 2.0).max(0.0))
}

/// One hop's frames from `from` (0 to 1, how far into the hop) to its
/// landing: (progress, share of the height).
pub fn hop_frames(from: f32) -> Vec<(f32, f32)> {
    let from = from.clamp(0.0, 1.0);
    (0..=HOP_FRAMES)
        .map(|i| {
            let p = i as f32 / HOP_FRAMES as f32;
            let at = from + (1.0 - from) * p;
            (p, lift(at * HOP, 1.0))
        })
        .collect()
}

/// The mark of an app asking for attention, from the mark of the app in
/// front: twice as long (Windows 11's is 32 DIP to 16), within the
/// `plate`; a dot stays a dot.
pub fn asking_mark((w, h): (f32, f32), plate: f32) -> (f32, f32) {
    if w <= h {
        (w, h)
    } else {
        ((2.0 * w).min(plate), h)
    }
}

/// How long the attention plate's pulses last before it stays lit,
/// seconds.
pub fn pulse_seconds() -> f32 {
    let [rise, hold, fade, rest] = PULSE;
    PULSES as f32 * (rise + hold + fade + rest) + rise
}

/// The attention plate's opacity over [`pulse_seconds`]: (progress,
/// opacity), [`PULSES`] pulses and then lit.
pub fn pulse_frames() -> Vec<(f32, f32)> {
    let [rise, hold, fade, rest] = PULSE;
    let total = pulse_seconds();
    let mut frames = vec![(0.0, 0.0)];
    let mut t = 0.0;
    for _ in 0..PULSES {
        for (step, value) in [(rise, 1.0), (hold, 1.0), (fade, 0.0), (rest, 0.0)] {
            t += step;
            frames.push((t / total, value));
        }
    }
    frames.push((1.0, 1.0));
    frames
}

/// The press and hops of one app's icon.
pub struct IconMotion {
    motion: Rc<Motion>,
    /// `p`: its scale; `l`: how high it is lifted, DIP.
    props: CompositionPropertySet,
    hopping: Rc<Cell<Option<Hopping>>>,
    turns: Cell<u64>,
    /// How high its hops go.
    height: Cell<f32>,
}

#[derive(Clone, Copy)]
struct Hopping {
    since: Instant,
    /// Until told to land.
    open: bool,
    turn: u64,
}

impl IconMotion {
    /// Takes `icon`'s transform: it shrinks about its middle, and hops
    /// up (or down, from a bar at the top).
    pub fn bind(motion: &Rc<Motion>, icon: &Visual, up: bool) -> Result<Self> {
        let props = icon.Compositor()?.CreatePropertySet()?;
        props.InsertScalar(h!("p"), 1.0)?;
        props.InsertScalar(h!("l"), 0.0)?;
        let way = if up { "-" } else { "+" };
        // Its middle read from its size, which a new look changes.
        let text = format!(
            "Matrix4x4.CreateTranslation(Vector3(-this.Target.Size.X / 2, -this.Target.Size.Y / 2, 0)) * Matrix4x4.CreateScale(Vector3(m.p, m.p, 1)) * Matrix4x4.CreateTranslation(Vector3(this.Target.Size.X / 2, this.Target.Size.Y / 2 {way} m.l, 0))"
        );
        let transform = motion.expression(&text, &[("m", &props.cast()?)])?;
        icon.StartAnimation(h!("TransformMatrix"), &transform)?;
        Ok(Self {
            motion: Rc::clone(motion),
            props,
            hopping: Rc::default(),
            turns: Cell::new(0),
            height: Cell::new(0.0),
        })
    }

    /// Pressed or let go: the icon shrinks or comes back with `m.snap`.
    pub fn press(&self, on: bool) -> Result<()> {
        if self.motion.reduced() {
            return self.props.InsertScalar(h!("p"), 1.0);
        }
        let to = if on { PRESSED } else { 1.0 };
        let spring = self.motion.spring(SNAP, None, to)?;
        self.props.StartAnimation(h!("p"), &spring)
    }

    /// Hops `hops` times, `height` high; `None`: until [`IconMotion::land`]
    /// (the caller keeps [`OPENING_LIMIT`]). Not while it hops already.
    pub fn hop(&self, hops: Option<u32>, height: f32) -> Result<()> {
        if self.motion.reduced() || height <= 0.0 || self.hopping.get().is_some() {
            return Ok(());
        }
        self.height.set(height);
        let a = self.frames(HOP, &hop_frames(0.0))?;
        match hops {
            Some(n) => {
                a.SetIterationBehavior(AnimationIterationBehavior::Count)?;
                a.SetIterationCount(n.max(1) as i32)?;
            }
            None => a.SetIterationBehavior(AnimationIterationBehavior::Forever)?,
        }
        self.run(&a, hops.is_none(), Instant::now())
    }

    /// Lands an icon hopping until told: it ends the hop it is in.
    pub fn land(&self) -> Result<()> {
        let Some(h) = self.hopping.get().filter(|h| h.open) else {
            return Ok(());
        };
        let t = h.since.elapsed().as_secs_f32();
        let left = (end_of_hop(t) - t).max(0.02);
        let a = self.frames(left, &hop_frames(1.0 - left / HOP))?;
        self.run(&a, false, h.since)
    }

    /// Key frames of the lift over `seconds`, joined in straight lines.
    fn frames(&self, seconds: f32, frames: &[(f32, f32)]) -> Result<ScalarKeyFrameAnimation> {
        let a = self.motion.keyframes(seconds, &[])?;
        let linear = self.props.Compositor()?.CreateLinearEasingFunction()?;
        let height = self.height.get();
        for &(at, share) in frames {
            a.InsertKeyFrameWithEasingFunction(at, share * height, &linear)?;
        }
        Ok(a)
    }

    /// Runs `a` on the lift; when it ends (and nothing replaced it), the
    /// icon may hop again.
    fn run(&self, a: &ScalarKeyFrameAnimation, open: bool, since: Instant) -> Result<()> {
        let turn = self.turns.get() + 1;
        self.turns.set(turn);
        self.hopping.set(Some(Hopping { since, open, turn }));
        let hopping = Rc::clone(&self.hopping);
        let props = self.props.clone();
        self.motion.batch(
            || props.StartAnimation(h!("l"), a),
            move || {
                if hopping.get().is_some_and(|h| h.turn == turn) {
                    hopping.set(None);
                }
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hop_starts_and_ends_on_the_ground_and_peaks_halfway() {
        assert_eq!(lift(0.0, 12.0), 0.0);
        assert!((lift(HOP / 2.0, 12.0) - 12.0).abs() < 1e-3);
        assert!(lift(HOP * 3.0, 12.0).abs() < 1e-2);
        assert!((0..200).all(|i| lift(i as f32 * 0.013, 12.0) >= 0.0));
    }

    #[test]
    fn a_stopped_hop_lands_at_its_end_after_one_hop_at_least() {
        assert!((end_of_hop(0.9) - 2.0 * HOP).abs() < 1e-6);
        assert!((end_of_hop(0.0) - HOP).abs() < 1e-6);
    }

    #[test]
    fn a_hop_stays_in_the_bar() {
        // Windows' bar: half the icon, the room above it.
        assert_eq!(hop_height(24.0, 48.0), 12.0);
        // Large icons: what room is left.
        assert_eq!(hop_height(40.0, 48.0), 4.0);
        assert_eq!(hop_height(48.0, 48.0), 0.0);
    }

    #[test]
    fn a_landing_goes_from_where_the_hop_is_to_the_ground() {
        let whole = hop_frames(0.0);
        assert_eq!(whole.first(), Some(&(0.0, 0.0)));
        assert!(whole.last().unwrap().1 < 1e-5);
        let late = hop_frames(0.75);
        assert!((late[0].1 - (PI * 0.75).sin()).abs() < 1e-5);
        assert!(late.windows(2).all(|w| w[1].1 <= w[0].1 + 1e-6));
    }

    #[test]
    fn an_app_asking_for_attention_has_a_mark_twice_the_front_s_within_its_plate() {
        assert_eq!(asking_mark((16.0, 3.0), 40.0), (32.0, 3.0));
        assert_eq!(asking_mark((16.0, 3.0), 28.0), (28.0, 3.0));
        assert_eq!(asking_mark((5.0, 5.0), 40.0), (5.0, 5.0));
    }

    #[test]
    fn the_attention_plate_pulses_as_windows_does_then_stays_lit() {
        let frames = pulse_frames();
        let total = pulse_seconds();
        // 3 × 1.67 s, and a last rise.
        assert!((total - (3.0 * 1.67 + 0.17)).abs() < 1e-3);
        // Lit at the end of each rise, out after each fade.
        let at = |seconds: f32| -> f32 {
            let p = seconds / total;
            let i = frames.iter().position(|f| f.0 >= p - 1e-6).unwrap();
            frames[i].1
        };
        assert_eq!(at(0.17), 1.0);
        assert_eq!(at(0.17 + 0.67), 1.0);
        assert_eq!(at(0.17 + 0.67 + 0.5), 0.0);
        assert_eq!(frames.last(), Some(&(1.0, 1.0)));
        assert!(frames.windows(2).all(|w| w[1].0 >= w[0].0));
    }
}
