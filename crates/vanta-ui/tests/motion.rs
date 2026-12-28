//! Motion on the real compositor, read back from the window's pixels: the
//! token springs follow their curves, a change mid-flight keeps the speed
//! (Windows' own springs stop dead), values come to rest exactly on their
//! targets with nothing left running, a spring called off in the frame it
//! starts leaves the compositor running, reduced motion lands at once and
//! fades, content enters and leaves, and a page comes and goes.
#![cfg(windows)]

mod common;

use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use vanta_ui::motion::{Animated, Prop, Spring, GENTLE, MOVE, SNAP};
use vanta_ui::tokens::motion::POP;
use vanta_ui::tokens::Theme;
use vanta_ui::{Ui, Window, WindowOptions};
use windows::core::{Interface, HSTRING};
use windows::UI::Color;
use windows::UI::Composition::{SpriteVisual, Visual};
use windows_numerics::{Vector2, Vector3};

const WHITE: Color = Color {
    A: 255,
    R: 255,
    G: 255,
    B: 255,
};

/// The top of the second row's square (see [`square`]).
const LOWER: f32 = 60.0;

/// How far ours is ahead of Windows' own spring in some frame after a turn
/// shown in the same one, at least: what it carries of its speed.
const CARRIED: f32 = 20.0;

/// A turn that showed only when Windows' own was this near to its end at
/// 700 says nothing: a spring is slow there and has little to carry. Seen
/// on a server that stood still for a moment.
const TOO_LATE: f32 = 640.0;

/// A window with a white 20-DIP square at (`x`, 20). Motion is not
/// reduced, whatever Windows' animation effects are.
fn stage(ui: &Ui, x: f32) -> (Window, SpriteVisual) {
    ui.motion().force_reduced(Some(false));
    let window = Window::new(
        ui,
        &WindowOptions {
            title: "vanta-ui motion test",
            size: (900.0, 100.0),
            position: Some(common::offscreen()),
            quiet: true,
            theme: Theme::Dark,
            title_bar: None,
            scale: None,
            ..WindowOptions::default()
        },
    )
    .unwrap();
    let square = square(ui, &window, x, 20.0);
    ui.run_until(|| false, Duration::from_millis(300)).unwrap();
    (window, square)
}

/// A white 20-DIP square at (`x`, `y`) in `window`.
fn square(ui: &Ui, window: &Window, x: f32, y: f32) -> SpriteVisual {
    let c = ui.compositor();
    let square = c.CreateSpriteVisual().unwrap();
    square
        .SetBrush(&c.CreateColorBrushWithColor(WHITE).unwrap())
        .unwrap();
    square.SetSize(Vector2 { X: 20.0, Y: 20.0 }).unwrap();
    square.SetOffset(Vector3 { X: x, Y: y, Z: 0.0 }).unwrap();
    window
        .root()
        .Children()
        .unwrap()
        .InsertAtTop(&square)
        .unwrap();
    square
}

/// Where the left edge of the square on the row whose top is `top` is
/// in `image`, in DIPs (none when not shown).
fn edge_at(image: &common::Image, scale: f32, top: f32) -> Option<f32> {
    let y = ((top + 10.0) * scale) as i32;
    (0..image.width)
        .find(|&x| image.rgb(x, y)[0] > 128)
        .map(|x| x as f32 / scale)
}

/// Where the square's left edge is now, in DIPs (none when not shown).
fn left_edge(window: &Window) -> Option<f32> {
    let image = common::capture(window.hwnd().unwrap(), true).unwrap();
    edge_at(&image, window.scale(), 20.0)
}

/// The left edges of the top row's square and the second row's, read
/// from one picture.
fn edges(window: &Window) -> (Option<f32>, Option<f32>) {
    let image = common::capture(window.hwnd().unwrap(), true).unwrap();
    let scale = window.scale();
    (edge_at(&image, scale, 20.0), edge_at(&image, scale, LOWER))
}

/// (milliseconds since `t0`, left edge) until `ms`; `at` runs once when
/// its time comes.
fn sample(
    ui: &Ui,
    window: &Window,
    t0: Instant,
    ms: u64,
    mut at: Option<(u64, Box<dyn FnOnce()>)>,
) -> Vec<(f32, f32)> {
    let mut samples = Vec::new();
    while t0.elapsed() < Duration::from_millis(ms) {
        ui.run_until(|| false, Duration::from_millis(1)).unwrap();
        if at
            .as_ref()
            .is_some_and(|(when, _)| t0.elapsed() >= Duration::from_millis(*when))
        {
            if let Some((_, f)) = at.take() {
                samples.push((t0.elapsed().as_secs_f32() * 1000.0, f32::NAN));
                f();
            }
        }
        if let Some(x) = left_edge(window) {
            samples.push((t0.elapsed().as_secs_f32() * 1000.0, x));
        }
    }
    samples
}

fn settle(ui: &Ui) {
    let motion = Rc::clone(ui.motion());
    assert!(
        ui.run_until(move || motion.running() == 0, Duration::from_secs(3))
            .unwrap(),
        "still running"
    );
}

/// From one picture to the next while nothing holds this thread up,
/// milliseconds: a frame of a 60 Hz screen and what the loop does.
const STEADY: f32 = 18.0;

/// The largest gap between the samples and `distance` × the spring's
/// progress, for the best start delay up to 80 ms, and that delay. The time
/// of a sample is read once its picture is there: one that came late may
/// have been taken as much earlier.
fn fit(samples: &[(f32, f32)], spring: Spring, from: f32, distance: f32) -> (f32, f32) {
    let mut before = None;
    let timed: Vec<(f32, f32, f32)> = samples
        .iter()
        .map(|&(t, x)| {
            let late = before.replace(t).map_or(0.0, |b| t - b - STEADY);
            (t, x, late.max(0.0))
        })
        .collect();
    (0..=80)
        .map(|delay| {
            let gap = |t: f32, x: f32| {
                let want = from + distance * spring.progress((t - delay as f32) / 1000.0);
                (x - want).abs()
            };
            let worst = timed
                .iter()
                .filter(|(_, x, _)| x.is_finite())
                .map(|&(t, x, late)| {
                    (0..=late as u32)
                        .map(|early| gap(t - early as f32, x))
                        .fold(f32::MAX, f32::min)
                })
                .fold(0.0, f32::max);
            (worst, delay as f32)
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .unwrap()
}

#[test]
fn the_token_springs_follow_their_curves_on_the_compositor() {
    let _only = common::exclusive();
    let ui = Ui::new().unwrap();
    for (spring, name) in [(GENTLE, "gentle"), (MOVE, "move"), (POP, "pop")] {
        let (window, square) = stage(&ui, 100.0);
        let animated = Animated::new(ui.motion(), &square.cast::<Visual>().unwrap()).unwrap();
        let t0 = Instant::now();
        animated
            .offset(
                Vector3 {
                    X: 400.0,
                    Y: 20.0,
                    Z: 0.0,
                },
                Some(spring),
            )
            .unwrap();
        let samples = sample(&ui, &window, t0, 700, None);
        let (worst, delay) = fit(&samples, spring, 100.0, 300.0);
        // A frame or two before the first one shows; the curve itself
        // within 4 % (sampling takes a few milliseconds per picture).
        assert!(delay <= 60.0, "{name}: starts {delay} ms late");
        assert!(
            worst < 12.0,
            "{name}: {worst} DIP off its curve: {samples:?}"
        );
        if spring == POP {
            let peak = samples.iter().map(|s| s.1).fold(0.0, f32::max);
            assert!(
                (404.0..=416.0).contains(&peak),
                "pop overshoots 3.8 %: {peak}"
            );
        }
        settle(&ui);
        assert_eq!(square.Offset().unwrap().X, 400.0);
    }
}

#[test]
fn a_change_mid_flight_keeps_the_speed_where_windows_stops_dead() {
    let _only = common::exclusive();
    let ui = Ui::new().unwrap();
    assert!(
        (0..5).any(|_| turned_in_time(&ui)),
        "five turns, and each showed too late"
    );
}

/// One turn, looked at; `false` when it showed [`TOO_LATE`].
fn turned_in_time(ui: &Ui) -> bool {
    // Ours on the top row, Windows' own under it: both start in one frame
    // and turn in one frame, so the frames a turn takes to show are the
    // same for both and only what each does after it differs.
    let (window, top) = stage(ui, 100.0);
    let below = square(ui, &window, 100.0, LOWER);
    let ours = Animated::new(ui.motion(), &top.cast().unwrap()).unwrap();
    let to = |x: f32| Vector3 {
        X: x,
        Y: 20.0,
        Z: 0.0,
    };
    let plain = |x: f32| {
        let s = ui.motion().spring(MOVE, None, x).unwrap();
        below
            .StartAnimation(&HSTRING::from("Offset.X"), &s)
            .unwrap();
    };
    let t0 = Instant::now();
    ours.offset(to(700.0), Some(MOVE)).unwrap();
    plain(700.0);
    // (ours, Windows' own) each frame; the turn is the pair of NaNs.
    let mut samples: Vec<(f32, f32)> = Vec::new();
    let mut turned = false;
    while t0.elapsed() < Duration::from_millis(600) {
        ui.run_until(|| false, Duration::from_millis(1)).unwrap();
        if !turned && t0.elapsed() >= Duration::from_millis(70) {
            turned = true;
            samples.push((f32::NAN, f32::NAN));
            ours.offset(to(100.0), Some(MOVE)).unwrap();
            plain(100.0);
        }
        if let (Some(a), Some(b)) = edges(&window) {
            samples.push((a, b));
        }
    }
    let turn = samples.iter().position(|s| s.0.is_nan()).unwrap();
    let (at, plain_at) = samples[..turn].last().copied().unwrap();
    let after = &samples[turn + 1..];
    let stopped = after.iter().map(|s| s.1).fold(f32::MIN, f32::max);
    // In one frame, not at the furthest each was seen: a slow server takes
    // few pictures, and where ours turns can fall between two of them.
    let ahead = after.iter().map(|s| s.0 - s.1).fold(f32::MIN, f32::max);
    let end = samples.last().unwrap().0;
    settle(ui);
    if stopped > TOO_LATE {
        eprintln!("the turn showed too late: {samples:?}");
        return false;
    }
    assert!(
        at > 120.0 && plain_at > 120.0,
        "moving when turned: {at}, {plain_at}"
    );
    assert!((end - 100.0).abs() < 2.0, "back at 100: {end}");
    // Both go on for the frames the turn takes to show; then Windows' own
    // turns at once, and ours goes on past that.
    assert!(
        ahead > CARRIED,
        "ours was {ahead} DIP ahead of Windows' own after the turn: {samples:?}"
    );
    true
}

#[test]
fn values_come_to_rest_exactly_on_their_targets_with_nothing_running() {
    let _only = common::exclusive();
    let ui = Ui::new().unwrap();
    let (_window, square) = stage(&ui, 10.0);
    let animated = Animated::new(ui.motion(), &square.cast::<Visual>().unwrap()).unwrap();
    // Twelve changes in quick succession: more than run at once.
    for i in 0..12 {
        let x = 10.0 + 37.3 * i as f32;
        animated
            .offset(
                Vector3 {
                    X: x,
                    Y: 20.0,
                    Z: 0.0,
                },
                Some(MOVE),
            )
            .unwrap();
        animated
            .size(
                Vector2 {
                    X: 20.0 + i as f32,
                    Y: 20.0,
                },
                Some(SNAP),
            )
            .unwrap();
        ui.run_until(|| false, Duration::from_millis(15)).unwrap();
    }
    animated.opacity(0.5, Some(POP)).unwrap();
    animated
        .scale(
            Vector3 {
                X: 0.97,
                Y: 0.97,
                Z: 1.0,
            },
            Some(SNAP),
        )
        .unwrap();
    assert!(animated.moving());
    assert!(ui.motion().running() > 0);
    settle(&ui);
    assert!(!animated.moving());
    let o = square.Offset().unwrap();
    assert_eq!((o.X, o.Y), (10.0 + 37.3 * 11.0, 20.0));
    assert_eq!(square.Size().unwrap().X, 31.0);
    assert_eq!(square.Opacity().unwrap(), 0.5);
    assert_eq!(square.Scale().unwrap().X, 0.97);
    assert_eq!(animated.target(Prop::Offset)[0], 10.0 + 37.3 * 11.0);

    // At rest nothing is started or drawn.
    let (started, drawn) = (ui.motion().started(), ui.surfaces().redraws());
    ui.run_until(|| false, Duration::from_millis(300)).unwrap();
    assert_eq!(ui.motion().started(), started);
    assert_eq!(ui.surfaces().redraws(), drawn);
    assert_eq!(ui.motion().running(), 0);
}

/// A press let go at once: on each value, a spring started and called
/// off in one frame, on a visual shown a while before. Windows 11 24H2's
/// desktop compositor failed on it (E_INVALIDARG) while the numbers the
/// springs move were added to the set in the frame they started.
#[test]
fn a_spring_called_off_in_the_frame_it_starts_leaves_the_compositor_running() {
    let _only = common::exclusive();
    let ui = Ui::new().unwrap();
    let (window, square) = stage(&ui, 10.0);
    let animated = Animated::new(ui.motion(), &square.cast::<Visual>().unwrap()).unwrap();
    ui.run_until(|| false, Duration::from_millis(300)).unwrap();
    // The square's left edge as the compositor draws it: on a whole pixel,
    // 10 DIP or near it on a scaled screen.
    let edge = left_edge(&window);
    assert!(edge.is_some_and(|x| (x - 10.0).abs() < 1.0), "{edge:?}");
    let at = Vector3 {
        X: 10.0,
        Y: 20.0,
        Z: 0.0,
    };
    let side = Vector2 { X: 20.0, Y: 20.0 };
    let whole = Vector3 {
        X: 1.0,
        Y: 1.0,
        Z: 1.0,
    };
    let pressed = Vector3 {
        X: 0.97,
        Y: 0.97,
        Z: 1.0,
    };
    animated.scale(pressed, Some(SNAP)).unwrap();
    animated.scale(whole, None).unwrap();
    animated
        .offset(Vector3 { X: 300.0, ..at }, Some(MOVE))
        .unwrap();
    animated.offset(at, None).unwrap();
    animated
        .size(Vector2 { X: 40.0, ..side }, Some(SNAP))
        .unwrap();
    animated.size(side, None).unwrap();
    animated.opacity(0.5, Some(POP)).unwrap();
    animated.opacity(1.0, None).unwrap();
    assert!(!animated.moving());
    settle(&ui);
    // The compositor still draws the window, the square where it was.
    assert_eq!(left_edge(&window), edge);
    assert_eq!(square.Scale().unwrap(), whole);
}

/// Every layout puts its things where they are: with Windows' animation
/// effects off each time faded them in anew, and the sidebar's mark was
/// hardly seen while a page was scrolled.
#[test]
fn reduced_motion_leaves_alone_what_is_there() {
    let _only = common::exclusive();
    let ui = Ui::new().unwrap();
    let (_window, square) = stage(&ui, 100.0);
    let animated = Animated::new(ui.motion(), &square.cast::<Visual>().unwrap()).unwrap();
    ui.motion().force_reduced(Some(true));
    let to = |x: f32| {
        let at = Vector3 {
            X: x,
            Y: 20.0,
            Z: 0.0,
        };
        animated.offset(at, Some(MOVE)).unwrap();
        animated.moving()
    };
    assert!(to(500.0), "it fades in");
    settle(&ui);
    assert!(!to(500.0), "it is there");
    assert!(to(200.0));
    ui.motion().force_reduced(None);
}

#[test]
fn reduced_motion_lands_at_once_and_fades() {
    let _only = common::exclusive();
    let ui = Ui::new().unwrap();
    let (window, square) = stage(&ui, 100.0);
    let animated = Animated::new(ui.motion(), &square.cast::<Visual>().unwrap()).unwrap();
    ui.motion().force_reduced(Some(true));
    assert!(ui.motion().reduced());
    let t0 = Instant::now();
    animated
        .offset(
            Vector3 {
                X: 500.0,
                Y: 20.0,
                Z: 0.0,
            },
            Some(MOVE),
        )
        .unwrap();
    // Set at once; shown only as it fades in.
    assert_eq!(square.Offset().unwrap().X, 500.0);
    let samples = sample(&ui, &window, t0, 400, None);
    ui.motion().force_reduced(None);
    assert!(
        samples.iter().all(|&(_, x)| x == 500.0),
        "never between: {samples:?}"
    );
    let first = samples.first().map_or(f32::MAX, |s| s.0);
    assert!(first < 200.0, "visible within the fade: {first} ms");
    settle(&ui);
    assert_eq!(square.Opacity().unwrap(), 1.0);
}

#[test]
fn content_enters_from_its_side_and_leaves_towards_the_other() {
    let _only = common::exclusive();
    let ui = Ui::new().unwrap();
    let (window, square) = stage(&ui, 300.0);
    let animated = Animated::new(ui.motion(), &square.cast::<Visual>().unwrap()).unwrap();
    let t0 = Instant::now();
    animated.enter(Vector2 { X: -1.0, Y: 0.0 }, 0).unwrap();
    let samples = sample(&ui, &window, t0, 400, None);
    settle(&ui);
    let first = samples.first().unwrap().1;
    assert!(
        (290.0..300.0).contains(&first),
        "comes in from the left: {samples:?}"
    );
    assert_eq!(square.Offset().unwrap().X, 300.0);
    assert_eq!(square.Opacity().unwrap(), 1.0);

    let gone = Rc::new(Cell::new(false));
    let flag = Rc::clone(&gone);
    animated
        .leave(Vector2 { X: 1.0, Y: 0.0 }, 0, move || flag.set(true))
        .unwrap();
    settle(&ui);
    assert!(gone.get());
    assert_eq!(square.Opacity().unwrap(), 0.0);
    assert_eq!(square.Offset().unwrap().X, 300.0, "put back where it was");
    assert!(left_edge(&window).is_none(), "not shown");
}

/// Where the square's top edge in the column of its left edge at `x` is
/// now, in DIPs (none when not shown).
fn top_edge(window: &Window, x: f32) -> Option<f32> {
    let image = common::capture(window.hwnd().unwrap(), true).unwrap();
    let scale = window.scale();
    let column = ((x + 10.0) * scale) as i32;
    (0..image.height)
        .find(|&y| image.rgb(column, y)[0] > 128)
        .map(|y| y as f32 / scale)
}

#[test]
fn a_page_rises_as_it_comes_and_fades_as_it_goes() {
    let _only = common::exclusive();
    let ui = Ui::new().unwrap();
    let (window, square) = stage(&ui, 300.0);
    let animated = Animated::new(ui.motion(), &square.cast::<Visual>().unwrap()).unwrap();
    let t0 = Instant::now();
    animated.page_in().unwrap();
    let mut tops = Vec::new();
    let mut shown = None;
    while t0.elapsed() < Duration::from_millis(600) {
        ui.run_until(|| false, Duration::from_millis(1)).unwrap();
        if let Some(y) = top_edge(&window, 300.0) {
            shown.get_or_insert(t0.elapsed());
            tops.push(y);
        }
    }
    settle(&ui);
    let out = vanta_ui::tokens::motion::PAGE_OUT;
    // Not before the page that goes has faded.
    let shown = shown.expect("shown");
    assert!(
        shown >= Duration::from_secs_f32(out * 0.8),
        "shown after {shown:?}"
    );
    let rise = vanta_ui::tokens::motion::PAGE_RISE;
    let first = *tops.first().expect("shown");
    assert!(
        first > 20.5 && first <= 20.0 + rise + 0.5,
        "comes from below: {tops:?}"
    );
    assert!(tops.iter().all(|&y| y >= 19.5), "never above: {tops:?}");
    assert!(
        tops.windows(2).all(|w| w[1] <= w[0] + 0.5),
        "rises: {tops:?}"
    );
    assert_eq!(square.Offset().unwrap().Y, 20.0);
    assert_eq!(square.Opacity().unwrap(), 1.0);

    let gone = Rc::new(Cell::new(None));
    let flag = Rc::clone(&gone);
    let t0 = Instant::now();
    animated
        .page_out(move || flag.set(Some(t0.elapsed())))
        .unwrap();
    // It only fades: it stays where it is while it shows.
    while gone.get().is_none() && t0.elapsed() < Duration::from_secs(2) {
        ui.run_until(|| false, Duration::from_millis(1)).unwrap();
        if let Some(y) = top_edge(&window, 300.0) {
            assert_eq!(y, 20.0);
        }
    }
    let took = gone.get().expect("done");
    assert!(
        took >= Duration::from_secs_f32(out * 0.8) && took < Duration::from_millis(300),
        "{took:?}"
    );
    assert_eq!(square.Opacity().unwrap(), 0.0);
    settle(&ui);
    assert!(top_edge(&window, 300.0).is_none(), "not shown");

    // Going while it comes: it leaves at once, never shown whole.
    animated.page_in().unwrap();
    ui.run_until(|| false, Duration::from_millis(120)).unwrap();
    let gone = Rc::new(Cell::new(false));
    let flag = Rc::clone(&gone);
    animated.page_out(move || flag.set(true)).unwrap();
    assert!(gone.get(), "at once");
    assert_eq!(square.Opacity().unwrap(), 0.0);
    let t0 = Instant::now();
    while t0.elapsed() < Duration::from_millis(200) {
        ui.run_until(|| false, Duration::from_millis(1)).unwrap();
        assert!(top_edge(&window, 300.0).is_none(), "not shown");
    }
    settle(&ui);

    // With reduced motion it fades in where it is, as late.
    ui.motion().force_reduced(Some(true));
    animated.page_in().unwrap();
    let t0 = Instant::now();
    while t0.elapsed() < Duration::from_millis(300) {
        ui.run_until(|| false, Duration::from_millis(1)).unwrap();
        if let Some(y) = top_edge(&window, 300.0) {
            assert_eq!(y, 20.0);
            assert!(t0.elapsed() >= Duration::from_secs_f32(out * 0.8));
        }
    }
    ui.motion().force_reduced(None);
    settle(&ui);
    assert_eq!(square.Opacity().unwrap(), 1.0);
}
