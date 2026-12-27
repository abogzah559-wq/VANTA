//! The performance overlay (`04` S5): a plate of readings over games.
//!
//! One small window, exactly the plate (`vanta_ui::Window::overlay`: on
//! top, never activated, the pointer passes through it, no redirection
//! bitmap). What it shows is one Direct2D surface over a plate of glass
//! or of the overlay's black (`glass::Kind::Solid`); the notch's two
//! shoulders are the compositor's own shapes. Nothing in it is a swap
//! chain and nothing presents frames: the desktop compositor composes it.
//! The surface is painted again only when what it shows changes, at most
//! once a second, when the readings come ([`crate::sensors::watch_with`],
//! asked only for what the plate shows: the frame-rate service measures
//! only while it shows a frame reading or must know the game).
//!
//! When the plate's width changes (a number gains a digit), the window
//! takes the larger of the two sizes, the plate moves to its new size
//! with `m.move` in the compositor, and the window takes the plate's size
//! once it is still. New readings the growing plate would show cut (it
//! grows by more than its padding hides) fade in once 60 % of the way is
//! done, as the island's pages: the reference hides its content while
//! its pill changes shape. The plate is placed in the window by the side
//! it is fixed to (its place), and the window's root is as large as the window
//! in the compositor's own frame, so the plate stays still on the screen
//! while the window changes round it.
//!
//! Per game (`04` S5.6): Topmost (the default), Low-impact (hidden while
//! the game holds the pointer: hidden or kept in its window; the
//! shortcut shows it for three seconds) or Off. The shortcut (Alt+E by
//! default, `Settings::shortcuts`) otherwise turns the overlay on or off,
//! as 0.1.0's did.
//!
//! `#![allow(unsafe_code)]`: the window's placement, capture exclusion,
//! the pointer's state and Direct2D drawing are Win32 and COM calls.
#![allow(unsafe_code)]

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

use vanta_core::overlay::{Compat, Metric, Overlay, Place, Template};
use vanta_core::settings::ComponentThresholds;
use vanta_fps::PresentMode;
use vanta_ui::glass::{self, Backdrop, Material, State as GlassState};
use vanta_ui::layout::Direction;
use vanta_ui::motion::Animated;
use vanta_ui::text::{Para, Style, Text};
use vanta_ui::tokens::motion::Spring;
use vanta_ui::tokens::Color;
use vanta_ui::tokens::{chart, motion::MOVE, motion::POP, motion::SNAP, radius, Theme, BG_OVERLAY};
use vanta_ui::widgets::Drawing;
use vanta_ui::{Ui, Window};
use windows::core::{Interface, Result};
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_OPEN, D2D_RECT_F, D2D_SIZE_F,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1DeviceContext, ID2D1Factory, ID2D1Geometry, D2D1_ARC_SEGMENT,
    D2D1_ARC_SIZE_SMALL, D2D1_CAP_STYLE_ROUND, D2D1_COMBINE_MODE_EXCLUDE, D2D1_DASH_STYLE_SOLID,
    D2D1_ELLIPSE, D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_LINE_JOIN_ROUND,
    D2D1_STROKE_STYLE_PROPERTIES, D2D1_SWEEP_DIRECTION_CLOCKWISE,
    D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetClipCursor, GetCursorInfo, GetSystemMetrics, SetWindowDisplayAffinity, SetWindowPos,
    CURSORINFO, CURSOR_SHOWING, HWND_TOPMOST, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN,
    SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    WDA_EXCLUDEFROMCAPTURE, WDA_NONE,
};
use windows::UI::Composition::{
    CompositionColorBrush, CompositionObject, CompositionPathGeometry, CompositionSpriteShape,
    ContainerVisual, ExpressionAnimation, Visual,
};
use windows_numerics::{Vector2, Vector3};

use super::overlay_face::{self as face, Ink, Kind, Laid, Mark, Readings, Tone};
use super::tokens::island::CONTENT_AT;
use super::tokens::overlay as t;
use crate::sensors::{self, Game, Needs};

/// The overlay's shortcut, as the tray's window holds it.
pub const SHORTCUT: i32 = 1;

/// A reading, as the readings' thread hands it to the UI thread.
#[derive(Clone, Debug, Default)]
struct Sample {
    readings: Readings,
    /// The game: its process, its program's file name, how it presents.
    game: Option<(u32, String, PresentMode)>,
}

/// What places the plate's window: a new one when any of it changes.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Spot {
    template: Template,
    place: Place,
    screen: RECT,
    /// Physical pixels a DIP: the screen's times the overlay's size.
    scale: f32,
    offset: [i16; 2],
    material: vanta_core::bar_look::Glass,
}

/// The plate on the screen.
struct Plate {
    spot: Spot,
    window: Window,
    _holder: ContainerVisual,
    moving: Animated,
    glass: glass::Plate,
    /// The glass's size, from the holder's as it moves.
    follow: ExpressionAnimation,
    /// The readings' surface and its holder, and what fades it.
    face: ContainerVisual,
    fading: Animated,
    drawing: Drawing,
    shoulders: Vec<Shoulder>,
    /// The theme behind it (`04` S6).
    backing: Rc<super::theme::Backing>,
    /// What the surface paints.
    laid: Rc<RefCell<Laid>>,
    /// The plate's size at rest, DIPs (with the notch's shoulders).
    size: (f32, f32),
    /// The window's rectangle now.
    rect: RECT,
    /// Whether the window is hidden from captures, as it was last told.
    hidden: Option<bool>,
}

impl Plate {
    /// Keeps it out of recordings and screenshots, or lets it in again.
    fn hide_from_capture(&mut self, hidden: bool) {
        if self.hidden.replace(hidden) == Some(hidden) {
            return;
        }
        let Some(hwnd) = self.window.hwnd() else {
            return;
        };
        let affinity = if hidden {
            WDA_EXCLUDEFROMCAPTURE
        } else {
            WDA_NONE
        };
        // SAFETY: a window of this thread.
        if let Err(e) = unsafe { SetWindowDisplayAffinity(hwnd, affinity) } {
            crate::log::error("overlay", &e);
        }
    }
}

#[derive(Default)]
struct State {
    ui: Weak<Ui>,
    on: bool,
    config: Overlay,
    themes: vanta_core::theme::Themes,
    thresholds: HashMap<String, ComponentThresholds>,
    watch: Option<(Needs, sensors::Watch)>,
    plate: Option<Plate>,
    /// Frame times, a second each, the last minute.
    graph: VecDeque<f32>,
    last: Option<Sample>,
    /// The cells painted last.
    painted: Vec<face::Cell>,
    /// Low-impact: the shortcut shows the plate until then.
    shown_until: Option<Instant>,
    /// The game the plate was last raised over.
    raised_for: Option<u32>,
    /// The microphone is muted (the island says, `04` S4).
    mic_muted: bool,
    /// The rule the overlay's check tries, in place of the game's own.
    trial: Option<Compat>,
    /// The game taken to play ([`pretend_game`]).
    pretend: Option<String>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
}

/// Whether the overlay is on in the settings.
pub fn wanted() -> bool {
    vanta_core::paths::data_dir()
        .is_some_and(|dir| vanta_core::settings::load_settings(&dir).overlay_enabled)
}

/// Whether it runs now.
pub fn on() -> bool {
    STATE.with(|s| s.borrow().on)
}

/// Follows `rule` over every game in place of its own (the overlay's
/// check, which compares them), or each game's own again.
pub fn try_rule(rule: Option<Compat>) {
    let on = STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.trial = rule;
        s.on
    });
    if on {
        refresh();
    }
}

/// The rule over the game `exe`: the one tried, or its own.
fn rule(trial: Option<Compat>, config: &Overlay, exe: &str) -> Compat {
    trial.unwrap_or_else(|| config.compat(exe))
}

/// Whether the plate shows over a game with the rule `compat`.
fn shows(compat: Compat, by_shortcut: bool, pointer_held: impl FnOnce() -> bool) -> bool {
    match compat {
        Compat::Off => false,
        Compat::LowImpact => by_shortcut || !pointer_held(),
        Compat::Topmost => true,
    }
}

/// Whether anything of it is there: it keeps the UI.
pub fn holds_ui() -> bool {
    STATE.with(|s| {
        let s = s.borrow();
        s.on || s.plate.is_some()
    })
}

/// The overlay's window (tests).
pub fn window() -> Option<Window> {
    STATE.with(|s| s.borrow().plate.as_ref().map(|p| p.window.clone()))
}

/// What the plate painted last (tests).
pub fn painted() -> Vec<face::Cell> {
    STATE.with(|s| s.borrow().painted.clone())
}

/// The game `exe` is taken to play in front from now on, or none again
/// (tests: no game runs while they do).
pub fn pretend_game(exe: Option<&str>) {
    let last = STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.pretend = exe.map(str::to_owned);
        s.last.clone()
    });
    if let Some(sample) = last {
        received(Sample {
            game: None,
            ..sample
        });
    }
}

/// Starts it on `ui`'s thread as the settings say, or takes it away;
/// the settings are read again (a change of them).
pub fn follow(ui: &Rc<Ui>) {
    let Some(dir) = vanta_core::paths::data_dir() else {
        return;
    };
    let s = vanta_core::settings::load_settings(&dir);
    if !s.overlay_enabled {
        stop();
        return;
    }
    let needs = needs(&s.overlay);
    follow_contrast(ui);
    STATE.with(|state| {
        let mut st = state.borrow_mut();
        st.ui = Rc::downgrade(ui);
        st.on = true;
        st.config = s.overlay.clone();
        st.themes = s.themes.clone();
        st.thresholds = s.thresholds.clone();
        st.painted.clear();
        let same = st.watch.as_ref().is_some_and(|(n, _)| *n == needs);
        if !same {
            st.watch = ui.poster().ok().map(|poster| {
                let watch = sensors::watch_with(needs, move |r| {
                    let sample = sample(r);
                    poster.post_quiet(move || received(sample));
                });
                (needs, watch)
            });
        }
    });
    if let Err(e) = super::theme::follow(ui, &s.themes) {
        crate::log::error("theme", &e);
    }
    // The new settings show at once, from the last reading.
    refresh();
}

/// The plate is drawn again though its readings are the same: its words or
/// their font are others.
pub fn again() {
    STATE.with(|s| s.borrow_mut().painted.clear());
    refresh();
}

/// The theme behind the plate gave it new colours (none: its own): the
/// face and the shoulders are drawn with them, the text with its shadow.
fn themed(look: Option<&vanta_core::theme::Look>) {
    face::colours::set_theme(look.map(|l| face::colours::Themed {
        text: face::colours::rgb(l.text),
        secondary: face::colours::rgb(l.secondary),
        plate: face::colours::rgb(l.plate),
    }));
    // While the plate is being made or resized it paints itself after.
    let _ = STATE.try_with(|s| {
        let Ok(s) = s.try_borrow() else {
            return;
        };
        let (Some(p), Some(ui)) = (&s.plate, s.ui.upgrade()) else {
            return;
        };
        let h = p.laid.borrow().h;
        let painted = p
            .drawing
            .repaint()
            .and_then(|()| p.shoulders.iter().try_for_each(|s| s.draw(h)))
            .and_then(|()| super::theme::text_shadow(&ui, p.drawing.visual(), look.is_some()));
        if let Err(e) = painted {
            crate::log::error("overlay", &e);
        }
    });
}

/// The plate in Windows' high contrast is the system's window colour
/// (its glass follows by itself): what the overlay paints on it follows
/// too, now and whenever it changes (watched once a UI: one made again
/// has another glass).
fn follow_contrast(ui: &Rc<Ui>) {
    thread_local! {
        static WATCHED: RefCell<Weak<vanta_ui::glass::Glass>> = const { RefCell::new(Weak::new()) };
    }
    let Ok(glass) = ui.glass() else {
        return;
    };
    face::colours::set_high_contrast(glass.state() == GlassState::HighContrast);
    if WATCHED.with(|w| w.borrow().upgrade().is_some_and(|g| Rc::ptr_eq(&g, &glass))) {
        return;
    }
    WATCHED.with(|w| *w.borrow_mut() = Rc::downgrade(&glass));
    let weak = Rc::downgrade(&glass);
    glass.watch(move || {
        let Some(glass) = weak.upgrade() else {
            return;
        };
        face::colours::set_high_contrast(glass.state() == GlassState::HighContrast);
        STATE.with(|s| {
            if let Some(p) = &s.borrow().plate {
                let h = p.laid.borrow().h;
                let painted = p
                    .drawing
                    .repaint()
                    .and_then(|()| p.shoulders.iter().try_for_each(|s| s.draw(h)));
                if let Err(e) = painted {
                    crate::log::error("overlay", &e);
                }
            }
        });
    });
}

/// Takes it away.
pub fn stop() {
    let gone = STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.on = false;
        s.graph.clear();
        s.last = None;
        s.painted.clear();
        s.shown_until = None;
        s.raised_for = None;
        (s.watch.take(), s.plate.take())
    });
    if let (_, Some(plate)) = &gone {
        super::island::plate_gone();
        plate.window.close();
    }
    drop(gone);
}

/// What the readings' thread must read for `o`.
fn needs(o: &Overlay) -> Needs {
    let shown = o.shown();
    let any = |ms: &[Metric]| shown.iter().any(|m| ms.contains(m));
    Needs {
        cpu: any(&[Metric::Cpu]),
        memory: any(&[Metric::Ram]),
        gpu: any(&[Metric::Gpu]),
        network: any(&[Metric::Network]),
        // The game in front is known by its frames; a rule that is the
        // default changes nothing over it.
        frames: shown.iter().any(|m| m.of_frames())
            || o.in_games_only
            || o.games.iter().any(|g| g.compat != Compat::Topmost),
        modes: false,
        processes: false,
        drives: false,
        hardware: sensors::Sensors {
            cpu: any(&[Metric::CpuTemp, Metric::CpuPower]),
            gpu: vanta_core::nvml::Wanted {
                temp: any(&[Metric::GpuTemp]),
                power: any(&[Metric::GpuPower]),
                memory: any(&[Metric::Vram]),
                ..Default::default()
            },
            battery: any(&[Metric::Battery]),
            zones: false,
        },
    }
}

/// The game in front as the plate needs it, how it presents not known.
fn game_in_front(front: &crate::hub::Front) -> Option<(u32, String, PresentMode)> {
    front
        .game
        .then(|| (front.pid, front.exe.clone(), PresentMode::Unknown))
}

/// The readings' thread's reading, as the plate needs it.
fn sample(r: &sensors::Reading) -> Sample {
    let hw = r.hardware.unwrap_or_default();
    let (fps, low, frame_ms, game) = match &r.game {
        Game::Playing {
            fps,
            low,
            frame_ms,
            pid,
            exe,
            mode,
            ..
        } => (
            Some(*fps),
            (*low > 0.0).then_some(*low),
            (*frame_ms > 0.0).then_some(*frame_ms),
            Some((
                *pid,
                exe.as_ref()
                    .and_then(|e| e.file_name())
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                *mode,
            )),
        ),
        // Frame rates are not known (their service is off, or not
        // installed), but whether a game is in front is.
        Game::Unknown => (None, None, None, game_in_front(&crate::hub::front())),
        Game::None => (None, None, None, None),
    };
    let memory = (r.memory.total > 0).then(|| r.memory.used as f64 * 100.0 / r.memory.total as f64);
    Sample {
        readings: Readings {
            fps,
            low,
            frame_ms,
            graph: Vec::new(),
            cpu: r.cpu,
            cpu_temp: hw.cpu_temp,
            cpu_power: hw.cpu_power,
            gpu: r.gpu.as_ref().and_then(|g| g.load),
            gpu_temp: hw.gpu_temp,
            gpu_power: hw.gpu_power,
            vram: hw.vram,
            ram: memory,
            network: r.network.as_ref().map(|n| (n.receive, n.send)),
            battery: hw.battery.map(|(charge, _)| charge),
            clock: None,
            mic_muted: false,
        },
        game,
    }
}

/// A reading came (on the UI thread).
fn received(mut sample: Sample) {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        if !s.on {
            return;
        }
        if let Some(exe) = &s.pretend {
            sample.game = Some((0, exe.clone(), PresentMode::Unknown));
        }
        let same_game = s.last.as_ref().and_then(|l| l.game.as_ref().map(|g| g.0))
            == sample.game.as_ref().map(|g| g.0);
        if !same_game {
            s.graph.clear();
        }
        if let Some(ms) = sample.readings.frame_ms {
            s.graph.push_back(ms as f32);
            while s.graph.len() > 60 {
                s.graph.pop_front();
            }
        }
        s.last = Some(sample);
    });
    refresh();
    super::island::reading();
}

/// Shows what the last reading says, as the settings and the game ask.
pub fn refresh() {
    if let Err(e) = show_now() {
        crate::log::error("overlay", &e);
    }
}

fn show_now() -> Result<()> {
    let (ui, config, thresholds, sample, graph, shown_until, mic_muted, trial) = STATE.with(|s| {
        let s = s.borrow();
        (
            s.ui.upgrade(),
            s.config.clone(),
            s.thresholds.clone(),
            s.last.clone(),
            s.graph.iter().copied().collect::<Vec<f32>>(),
            s.shown_until,
            s.mic_muted,
            s.trial,
        )
    });
    let (Some(ui), Some(sample)) = (ui, sample) else {
        return Ok(());
    };
    let game = sample.game.as_ref();
    let compat = game.map_or(Compat::Topmost, |g| rule(trial, &config, &g.1));
    let shown_by_shortcut = shown_until.is_some_and(|t| Instant::now() < t);
    let visible =
        shows(compat, shown_by_shortcut, pointer_held) && (game.is_some() || !config.in_games_only);
    let mut readings = sample.readings.clone();
    readings.graph = graph;
    readings.mic_muted = mic_muted;
    if config.shown().contains(&Metric::Clock) {
        readings.clock = Some(clock_now());
    }
    let words = |s: &str| crate::i18n::tr(s).to_string();
    let cells = face::cells(&readings, &config, &thresholds, &words);
    if !visible || cells.is_empty() {
        STATE.with(|s| {
            if let Some(p) = &s.borrow().plate {
                p.window.hide();
            }
        });
        super::island::plate_hidden();
        return Ok(());
    }
    let changed = STATE.with(|s| s.borrow().painted != cells);
    let spot = spot_for(&config);
    let fresh = STATE.with(|s| {
        s.borrow()
            .plate
            .as_ref()
            .is_none_or(|p| Some(p.spot) != spot)
    });
    let Some(spot) = spot else {
        return Ok(());
    };
    if fresh {
        let old = STATE.with(|s| s.borrow_mut().plate.take());
        if let Some(p) = old {
            super::island::plate_gone();
            p.window.close();
        }
    }
    if changed || fresh {
        let text = ui.text()?;
        let rtl = crate::i18n::is_arabic();
        let laid = face::lay(
            &cells,
            config.template,
            &|s: &str, k: Kind| measure(&text, s, k, rtl),
            rtl,
        );
        if fresh {
            let themes = STATE.with(|s| s.borrow().themes.clone());
            let plate = make(&ui, spot, laid, &themes)?;
            let window = plate.window.clone();
            STATE.with(|s| s.borrow_mut().plate = Some(plate));
            super::island::plate_made(&window);
        } else {
            resized(&ui, laid)?;
        }
        STATE.with(|s| s.borrow_mut().painted = cells);
    }
    STATE.with(|s| {
        if let Some(p) = s.borrow_mut().plate.as_mut() {
            p.hide_from_capture(config.hidden_from_capture);
        }
    });
    let raise = STATE.with(|s| {
        let mut s = s.borrow_mut();
        let pid = game.map(|g| g.0);
        let new = pid.is_some() && s.raised_for != pid;
        s.raised_for = pid;
        new
    });
    // What waits for its moves runs as they are set: the state is not held
    // meanwhile.
    let plate = STATE.with(|s| {
        let s = s.borrow();
        s.plate
            .as_ref()
            .map(|p| (p.window.clone(), p.moving.clone()))
    });
    if let Some((window, moving)) = plate {
        // It comes in as entering content does (`02` §5: opacity, `m.pop`;
        // no travel in a window the plate's size); it goes at once.
        if !window.visible() {
            let shown = moving.opacity(0.0, None).and_then(|()| {
                window.show(false);
                moving.opacity(1.0, Some(POP))
            });
            if let Err(e) = shown {
                crate::log::error("overlay", &e);
            }
        }
        if raise {
            if let Some(hwnd) = window.hwnd() {
                on_top(hwnd);
            }
        }
    }
    Ok(())
}

/// The shortcut was pressed: over a Low-impact game that holds the
/// pointer it shows the plate for three seconds; otherwise it turns the
/// overlay on or off.
pub fn shortcut() {
    let held = STATE.with(|s| {
        let s = s.borrow();
        s.on && s
            .last
            .as_ref()
            .and_then(|l| l.game.as_ref())
            .is_some_and(|g| rule(s.trial, &s.config, &g.1) == Compat::LowImpact)
            && pointer_held()
    });
    if held {
        let ui = STATE.with(|s| {
            let mut s = s.borrow_mut();
            s.shown_until = Some(Instant::now() + t::SHOWN_FOR);
            s.ui.upgrade()
        });
        refresh();
        if let Some(ui) = ui {
            let _ = ui.after(t::SHOWN_FOR, refresh);
        }
        return;
    }
    let turned = super::App::running().map_or(Ok(()), |app| app.set_overlay(!wanted()));
    if let Err(e) = turned {
        crate::log::error("overlay", &e);
    }
}

/// The plate at rest, as the island grows from it (`04` S4).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Resting {
    /// The plate's window, physical pixels: the plate fills it once it
    /// is still.
    pub rect: RECT,
    /// Its screen's rectangle.
    pub screen: RECT,
    /// Physical pixels a DIP: the screen's times the overlay's size.
    pub scale: f32,
    pub place: Place,
    pub template: Template,
    /// The plate's size, DIPs (a notch's with its shoulders).
    pub size: (f32, f32),
    /// Its corners, DIPs.
    pub radius: f32,
}

/// The plate at rest, while it shows.
pub fn resting() -> Option<Resting> {
    STATE.with(|s| {
        let s = s.borrow();
        let p = s.plate.as_ref()?;
        p.window.visible().then(|| Resting {
            rect: rect_for(&p.spot, p.size),
            screen: p.spot.screen,
            scale: p.spot.scale,
            place: p.spot.place,
            template: p.spot.template,
            size: p.size,
            radius: corners(p.spot.template, p.size.1),
        })
    })
}

/// The side of the plate the island grows from: 0 start, 0.5 middle, 1
/// end, on each axis.
pub fn grows_from(place: Place) -> (f32, f32) {
    anchor(place)
}

/// The plate fades out while the island's panel covers it (`shown`
/// false, at once) and back in `delay` seconds from now, as the panel
/// shrinks back into it.
pub fn fade(shown: bool, delay: f32) {
    let moving = STATE.with(|s| s.borrow().plate.as_ref().map(|p| p.moving.clone()));
    let Some(moving) = moving else {
        return;
    };
    let done = if shown {
        moving.opacity_after(1.0, SNAP, delay)
    } else {
        moving.opacity(0.0, Some(SNAP))
    };
    if let Err(e) = done {
        crate::log::error("overlay", &e);
    }
}

/// The last readings (the island's System page keeps their minute).
pub fn readings() -> Option<Readings> {
    STATE.with(|s| s.borrow().last.as_ref().map(|l| l.readings.clone()))
}

/// The plate's cells as they are now, each with the reading it begins
/// with, the clock's left out: the island's System page shows them large.
pub fn rows() -> Vec<(Metric, face::Cell)> {
    STATE.with(|s| {
        let s = s.borrow();
        let Some(last) = s.last.as_ref() else {
            return Vec::new();
        };
        let mut r = last.readings.clone();
        r.graph = s.graph.iter().copied().collect();
        rows_of(&r, &s.config, &s.thresholds)
    })
}

/// [`rows`] of the overlay `s` has, with the made-up readings.
pub(super) fn sample_rows(s: &vanta_core::settings::Settings) -> Vec<(Metric, face::Cell)> {
    rows_of(&sample_readings(), &s.overlay, &s.thresholds)
}

fn rows_of(
    r: &Readings,
    o: &Overlay,
    thresholds: &HashMap<String, ComponentThresholds>,
) -> Vec<(Metric, face::Cell)> {
    let words = |w: &str| crate::i18n::tr(w).to_string();
    face::metric_cells(r, o, thresholds, &words)
        .into_iter()
        .filter(|(m, _)| *m != Metric::Clock)
        .collect()
}

/// A game plays: the frame service reads one in front.
pub fn playing() -> bool {
    STATE.with(|s| s.borrow().last.as_ref().is_some_and(|l| l.game.is_some()))
}

/// The microphone was muted or unmuted (the island, `04` S4): the plate
/// says so.
pub fn set_mic_muted(muted: bool) {
    let changed = STATE.with(|s| {
        let mut s = s.borrow_mut();
        let changed = s.mic_muted != muted;
        s.mic_muted = muted;
        changed && s.on
    });
    if changed {
        refresh();
    }
}

/// A phase of the island's focus timer ended (`04` S4): an outline of the
/// accent round the plate shows twice and fades.
pub fn pulse() {
    let made = STATE.with(|s| -> Result<()> {
        let s = s.borrow();
        let (Some(p), Some(ui)) = (s.plate.as_ref(), s.ui.upgrade()) else {
            return Ok(());
        };
        let c = ui.compositor();
        let (w, h) = p.size;
        let stroke = t::PULSE_STROKE;
        let geometry = c.CreateRoundedRectangleGeometry()?;
        geometry.SetOffset(Vector2 {
            X: stroke / 2.0,
            Y: stroke / 2.0,
        })?;
        geometry.SetSize(Vector2 {
            X: (w - stroke).max(0.0),
            Y: (h - stroke).max(0.0),
        })?;
        let r = (corners(p.spot.template, h) - stroke / 2.0).max(0.0);
        geometry.SetCornerRadius(Vector2 { X: r, Y: r })?;
        let shape = c.CreateSpriteShapeWithGeometry(&geometry)?;
        let accent = vanta_ui::tokens::accent_seen(ui.accent(), Theme::Dark);
        shape.SetStrokeBrush(&c.CreateColorBrushWithColor(vanta_ui::surface::ui_color(accent))?)?;
        shape.SetStrokeThickness(stroke)?;
        let ring = c.CreateShapeVisual()?;
        ring.SetSize(Vector2 { X: w, Y: h })?;
        ring.Shapes()?.Append(&shape)?;
        ring.SetOpacity(0.0)?;
        p._holder.Children()?.InsertAtTop(&ring)?;
        let motion = ui.motion();
        let fade = motion.keyframes(
            t::PULSE_FOR,
            &[(0.0, 0.0), (0.15, 1.0), (0.45, 0.0), (0.6, 1.0), (1.0, 0.0)],
        )?;
        let holder = p._holder.clone();
        let ring_in = ring.clone();
        motion.batch(
            || ring.StartAnimation(&windows::core::HSTRING::from("Opacity"), &fade),
            move || {
                let _ = holder.Children().and_then(|c| c.Remove(&ring_in));
            },
        )
    });
    if let Err(e) = made {
        crate::log::error("overlay", &e);
    }
}

/// What a game's self-test learns (`04` S5.6): a game whose frames go
/// straight to the screen alone and are composed with the plate over it
/// is better with the plate hidden while it plays.
pub fn learned(alone: PresentMode, with_plate: PresentMode) -> Compat {
    let straight = |m: PresentMode| m != PresentMode::Unknown && !m.composed();
    if straight(alone) && with_plate.composed() {
        Compat::LowImpact
    } else {
        Compat::Topmost
    }
}

/// The game holds the pointer: hidden, or kept inside part of the
/// screens.
fn pointer_held() -> bool {
    let mut info = CURSORINFO {
        cbSize: std::mem::size_of::<CURSORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: `info` is ours, its size set.
    let hidden =
        unsafe { GetCursorInfo(&mut info) }.is_ok() && info.flags.0 & CURSOR_SHOWING.0 == 0;
    let mut clip = RECT::default();
    // SAFETY: plain queries; `clip` is ours.
    let clipped = unsafe {
        GetClipCursor(&mut clip).is_ok() && {
            let x = GetSystemMetrics(SM_XVIRTUALSCREEN);
            let y = GetSystemMetrics(SM_YVIRTUALSCREEN);
            let all = RECT {
                left: x,
                top: y,
                right: x + GetSystemMetrics(SM_CXVIRTUALSCREEN),
                bottom: y + GetSystemMetrics(SM_CYVIRTUALSCREEN),
            };
            clip != all
        }
    };
    hidden || clipped
}

/// The time as Windows' clock shows it: 24-hour or 12-hour with the
/// locale's AM or PM.
fn clock_now() -> String {
    let n = super::clock::now();
    if super::clock::windows_h24() {
        format!("{:02}:{:02}", n.hour, n.minute)
    } else {
        let h = match n.hour % 12 {
            0 => 12,
            h => h,
        };
        format!("{h}:{:02}", n.minute)
    }
}

/// A text's measures (see [`face::Ink`]).
fn measure(text: &Text, s: &str, kind: Kind, rtl: bool) -> Ink {
    let arabic = s.chars().any(|c| ('\u{0600}'..='\u{06FF}').contains(&c));
    match layout(text, s, kind, rtl) {
        Ok(l) if arabic => Ink {
            width: l.size().w,
            above: l.baseline(),
            below: (l.size().h - l.baseline()).max(0.0),
        },
        Ok(l) => Ink {
            width: l.size().w,
            above: l.cap_height(),
            below: 0.0,
        },
        Err(_) => Ink {
            width: 0.0,
            above: 0.0,
            below: 0.0,
        },
    }
}

fn style(kind: Kind) -> Style {
    match kind {
        Kind::Label => Style::MICRO,
        Kind::Number => Style::BODY_STRONG.number(),
        Kind::Unit => Style::CAPTION,
    }
}

fn layout(text: &Text, s: &str, kind: Kind, rtl: bool) -> Result<Rc<vanta_ui::text::TextLayout>> {
    let direction = if rtl && kind != Kind::Number {
        Direction::Rtl
    } else {
        Direction::Ltr
    };
    text.layout(
        s,
        style(kind),
        Para::new(direction).single_line(),
        f32::INFINITY,
    )
}

/// Where the plate goes now; none without a screen.
fn spot_for(o: &Overlay) -> Option<Spot> {
    let mut screens = super::bar::monitors();
    if screens.is_empty() {
        return None;
    }
    let (monitor, screen) = if o.monitor == 0 {
        // The main one.
        screens[0]
    } else {
        // One under another starts as far left as it: the upper first.
        screens.sort_by_key(|(_, r)| (r.left, r.top));
        screens[(usize::from(o.monitor) - 1).min(screens.len() - 1)]
    };
    Some(Spot {
        template: o.template,
        place: o.placed(),
        screen,
        scale: super::bar::monitor_scale(monitor) * o.factor(),
        offset: o.offset,
        material: o.material,
    })
}

/// The side the plate is fixed to on each axis: 0 start, 0.5 middle,
/// 1 end.
fn anchor(place: Place) -> (f32, f32) {
    let (x, y) = place.at();
    ((x + 1) as f32 / 2.0, (y + 1) as f32 / 2.0)
}

/// The plate's corners, DIPs.
fn corners(template: Template, h: f32) -> f32 {
    match template {
        Template::Notch => t::NOTCH_RADIUS,
        Template::Island => h / 2.0,
        Template::Bar => 0.0,
        Template::Corner => radius::LG,
        Template::Vertical => radius::MD,
        Template::Minimal => radius::XS,
    }
}

/// The plate's size for `laid` (DIPs): a notch's with its shoulders, a
/// bar the screen's width.
fn plate_size(spot: &Spot, laid: &Laid) -> (f32, f32) {
    match spot.template {
        Template::Notch => (laid.w + 2.0 * t::SHOULDER, laid.h),
        Template::Bar => (
            (spot.screen.right - spot.screen.left) as f32 / spot.scale,
            laid.h,
        ),
        _ => (laid.w, laid.h),
    }
}

/// The window's rectangle for a plate of `size` DIPs at `spot`: fixed to
/// its place's sides, `EDGE_GAP` from the screen's edges unless fused to
/// them (a notch, a bar), moved by the offset, kept on the screen.
fn rect_for(spot: &Spot, size: (f32, f32)) -> RECT {
    let s = spot.scale;
    let (ax, ay) = spot.place.at();
    let mut w = (size.0 * s).ceil() as i32;
    let mut h = (size.1 * s).ceil() as i32;
    // Centred: an even width, so the plate stays on whole pixels whatever
    // its width.
    if ax == 0 {
        w += w % 2;
    }
    if ay == 0 {
        h += h % 2;
    }
    let fused = matches!(spot.template, Template::Notch | Template::Bar);
    let gap = if fused {
        0
    } else {
        (t::EDGE_GAP * s).round() as i32
    };
    let r = spot.screen;
    let (sw, sh) = (r.right - r.left, r.bottom - r.top);
    w = w.min(sw);
    h = h.min(sh);
    let x = match ax {
        -1 => r.left + gap,
        0 => r.left + (sw - w) / 2,
        _ => r.right - gap - w,
    } + (f32::from(spot.offset[0]) * s).round() as i32;
    let y = match ay {
        -1 => r.top + gap,
        0 => r.top + (sh - h) / 2,
        _ => r.bottom - gap - h,
    } + (f32::from(spot.offset[1]) * s).round() as i32;
    let x = x.clamp(r.left, r.right - w);
    let y = y.clamp(r.top, r.bottom - h);
    RECT {
        left: x,
        top: y,
        right: x + w,
        bottom: y + h,
    }
}

/// A rectangle as large as both, fixed to the same sides.
fn larger(spot: &Spot, a: (f32, f32), b: (f32, f32)) -> RECT {
    rect_for(spot, (a.0.max(b.0), a.1.max(b.1)))
}

/// Keeps the plate above the game.
fn on_top(hwnd: HWND) {
    // SAFETY: a window of this thread.
    unsafe {
        let _ = SetWindowPos(
            hwnd,
            Some(HWND_TOPMOST),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
    }
}

/// Makes the plate's window and visuals for `laid` at `spot`.
fn make(ui: &Rc<Ui>, spot: Spot, laid: Laid, themes: &vanta_core::theme::Themes) -> Result<Plate> {
    let size = plate_size(&spot, &laid);
    let rect = rect_for(&spot, size);
    let window = Window::overlay(ui, rect, Theme::Dark, spot.scale)?;
    window.set_title(crate::i18n::tr("VANTA overlay"))?;
    let solid = spot.material == vanta_core::bar_look::Glass::Solid;
    if !solid {
        window.use_host_backdrop();
    }
    let themes = themes.clone();
    let d = dress(
        ui,
        window.root(),
        &spot,
        laid,
        Backdrop::Host,
        |glass, s| {
            super::theme::Backing::new(
                ui,
                &themes,
                glass,
                super::theme::Place::Plate,
                &[s],
                // The island's: it grows from this plate in its colours.
                super::theme::dimmest(),
                themed,
            )
        },
    )?;
    Ok(Plate {
        spot,
        window,
        _holder: d.holder,
        moving: d.moving,
        glass: d.glass,
        follow: d.follow,
        face: d.face,
        fading: d.fading,
        drawing: d.drawing,
        shoulders: d.shoulders,
        backing: d.backing,
        laid: d.laid,
        size: d.size,
        rect,
        hidden: None,
    })
}

/// Readings a stage's plate shows while the overlay reads none, and the
/// Overlay page's always: a game at 120 frames a second on a PC at ease
/// (made up, as the Gallery's).
pub(super) fn sample_readings() -> Readings {
    Readings {
        fps: Some(120.0),
        low: Some(96.0),
        frame_ms: Some(8.3),
        graph: (0..60)
            .map(|i| 8.3 + 0.6 * ((i as f32) * 0.7).sin())
            .collect(),
        cpu: Some(14.0),
        cpu_temp: Some(58.0),
        cpu_power: Some(35.0),
        gpu: Some(38.0),
        gpu_temp: Some(54.0),
        gpu_power: Some(120.0),
        vram: Some(41.0),
        ram: Some(46.0),
        network: Some((24e6, 2e6)),
        battery: Some(80),
        clock: None,
        mic_muted: false,
    }
}

/// The overlay's plate at rest drawn on a stage (`04` S7: the island at
/// rest, as the desktop's preview and a kit's card show it).
pub struct Staged {
    _dressed: Dressed,
    area: ContainerVisual,
}

impl Staged {
    /// What holds it (in the stage's screen).
    pub fn visual(&self) -> &ContainerVisual {
        &self.area
    }
}

/// The plate `s` gives the overlay, drawn in `parent`, which stands for a
/// screen `screen` DIPs large shown at `scale` pixels a DIP: its
/// template, place, size and material, the readings it shows (the live
/// ones, made-up ones while it reads none) and the theme `s` chooses
/// behind it, still. None when it shows no reading.
pub fn staged(
    ui: &Rc<Ui>,
    parent: &ContainerVisual,
    screen: (f32, f32),
    scale: f32,
    s: &vanta_core::settings::Settings,
) -> Result<Option<Staged>> {
    let live = STATE.with(|st| {
        let st = st.borrow();
        st.last.as_ref().map(|l| {
            let mut r = l.readings.clone();
            r.graph = st.graph.iter().copied().collect();
            r
        })
    });
    let Some(laid) = laid_for(ui, s, live.unwrap_or_else(sample_readings))? else {
        return Ok(None);
    };
    placed_on(ui, parent, screen, scale, s, laid, (0.0, 0.0)).map(Some)
}

/// [`staged`] with the made-up readings, whatever the overlay reads now,
/// moved from its place as the overlay is (the Overlay page's stage,
/// `07` P9): as far of `screen` as it is of the screen it shows on.
pub fn staged_sample(
    ui: &Rc<Ui>,
    parent: &ContainerVisual,
    screen: (f32, f32),
    scale: f32,
    s: &vanta_core::settings::Settings,
) -> Result<Option<Staged>> {
    let Some(laid) = laid_for(ui, s, sample_readings())? else {
        return Ok(None);
    };
    let real = spot_for(&s.overlay).map_or(screen, |spot| {
        // The spot's scale has the overlay's own size in it.
        let dip = spot.scale / s.overlay.factor();
        let r = spot.screen;
        (
            (r.right - r.left) as f32 / dip,
            (r.bottom - r.top) as f32 / dip,
        )
    });
    let [x, y] = s.overlay.offset.map(f32::from);
    let factor = s.overlay.factor();
    let moved = (
        x * factor * screen.0 / real.0.max(1.0),
        y * factor * screen.1 / real.1.max(1.0),
    );
    placed_on(ui, parent, screen, scale, s, laid, moved).map(Some)
}

/// How much of a screen [`staged_sample`]'s plate takes, DIPs, with its
/// gap from the edges; a bar's what it holds. None when it shows no
/// reading.
pub fn sample_size(ui: &Rc<Ui>, s: &vanta_core::settings::Settings) -> Result<Option<(f32, f32)>> {
    let Some(laid) = laid_for(ui, s, sample_readings())? else {
        return Ok(None);
    };
    let o = &s.overlay;
    let more = match o.template {
        Template::Notch => (2.0 * t::SHOULDER, 0.0),
        Template::Bar => (0.0, 0.0),
        _ => (2.0 * t::EDGE_GAP, 2.0 * t::EDGE_GAP),
    };
    let factor = o.factor();
    Ok(Some((
        (laid.w + more.0) * factor,
        (laid.h + more.1) * factor,
    )))
}

/// The plate's face for `readings` as `s` has the overlay (the time as it
/// is now); none when it shows no reading.
fn laid_for(
    ui: &Rc<Ui>,
    s: &vanta_core::settings::Settings,
    mut readings: Readings,
) -> Result<Option<Laid>> {
    let o = &s.overlay;
    if o.shown().contains(&Metric::Clock) {
        readings.clock = Some(clock_now());
    }
    let words = |t: &str| crate::i18n::tr(t).to_string();
    let cells = face::cells(&readings, o, &s.thresholds, &words);
    if cells.is_empty() {
        return Ok(None);
    }
    let text = ui.text()?;
    let rtl = crate::i18n::is_arabic();
    Ok(Some(face::lay(
        &cells,
        o.template,
        &|t: &str, k: Kind| measure(&text, t, k, rtl),
        rtl,
    )))
}

/// Draws the plate `laid` on a stage (see [`staged`]), `moved` that far
/// from its place, DIPs of `screen`, and kept on it.
fn placed_on(
    ui: &Rc<Ui>,
    parent: &ContainerVisual,
    screen: (f32, f32),
    scale: f32,
    s: &vanta_core::settings::Settings,
    laid: Laid,
    moved: (f32, f32),
) -> Result<Staged> {
    let o = &s.overlay;
    // The overlay's own size: the plate is drawn that much larger.
    let factor = o.factor();
    let fused = matches!(o.template, Template::Notch | Template::Bar);
    let gap = if fused { 0.0 } else { t::EDGE_GAP };
    let room = (
        (screen.0 / factor - 2.0 * gap).max(1.0),
        (screen.1 / factor - 2.0 * gap).max(1.0),
    );
    let spot = Spot {
        template: o.template,
        place: o.placed(),
        screen: RECT {
            left: 0,
            top: 0,
            right: (room.0 * scale * factor).round() as i32,
            bottom: (room.1 * scale * factor).round() as i32,
        },
        scale: scale * factor,
        offset: [0, 0],
        material: o.material,
    };
    let size = plate_size(&spot, &laid);
    let (ax, ay) = anchor(o.placed());
    let kept = |moved: f32, at: f32, room: f32, size: f32| {
        let free = (room - size).max(0.0);
        // Its place, and as far as the screen goes from there.
        let own = at * free;
        moved.clamp(-own - gap * factor, free - own + gap * factor)
    };
    let moved = (
        kept(moved.0, ax, room.0 * factor, size.0 * factor),
        kept(moved.1, ay, room.1 * factor, size.1 * factor),
    );
    let c = ui.compositor();
    let area = c.CreateContainerVisual()?;
    area.SetScale(Vector3 {
        X: factor,
        Y: factor,
        Z: 1.0,
    })?;
    area.SetOffset(Vector3 {
        X: gap * factor + moved.0,
        Y: gap * factor + moved.1,
        Z: 0.0,
    })?;
    area.SetSize(Vector2 {
        X: room.0,
        Y: room.1,
    })?;
    parent.Children()?.InsertAtTop(&area)?;
    let theme = s.themes.current.clone();
    let dressed = dress(ui, &area, &spot, laid, Backdrop::Window, |glass, size| {
        super::theme::Backing::pinned(
            ui,
            theme.as_deref(),
            glass,
            super::theme::Place::Plate,
            &[size],
            super::theme::dimmest(),
        )
    })?;
    Ok(Staged {
        _dressed: dressed,
        area,
    })
}

/// What a plate is made of: its holder (as large as the plate, fixed to
/// its place's sides in `parent`), its glass on `backdrop`, the theme
/// behind it (`backing`, given the glass and its size), a notch's
/// shoulders and the readings' surface.
struct Dressed {
    holder: ContainerVisual,
    moving: Animated,
    glass: glass::Plate,
    follow: ExpressionAnimation,
    face: ContainerVisual,
    fading: Animated,
    drawing: Drawing,
    shoulders: Vec<Shoulder>,
    backing: Rc<super::theme::Backing>,
    laid: Rc<RefCell<Laid>>,
    size: (f32, f32),
}

/// Makes a plate for `laid` at `spot` in `parent` (see [`Dressed`]).
fn dress(
    ui: &Rc<Ui>,
    parent: &ContainerVisual,
    spot: &Spot,
    laid: Laid,
    backdrop: Backdrop,
    backing: impl FnOnce(&glass::Plate, (f32, f32)) -> Result<Rc<super::theme::Backing>>,
) -> Result<Dressed> {
    let size = plate_size(spot, &laid);
    let solid = spot.material == vanta_core::bar_look::Glass::Solid;
    let c = ui.compositor();
    let (ax, ay) = anchor(spot.place);
    let holder = c.CreateContainerVisual()?;
    holder.SetAnchorPoint(Vector2 { X: ax, Y: ay })?;
    holder.SetRelativeOffsetAdjustment(Vector3 {
        X: ax,
        Y: ay,
        Z: 0.0,
    })?;
    holder.SetSize(Vector2 {
        X: size.0,
        Y: size.1,
    })?;
    holder.SetClip(&c.CreateInsetClip()?)?;
    parent.Children()?.InsertAtTop(&holder)?;
    let moving = Animated::new(ui.motion(), &holder.cast::<Visual>()?)?;

    // The plate: a notch's runs past the edge it is fused to by its
    // corners' radius and is as wide as the holder less its shoulders.
    let notch = spot.template == Template::Notch;
    let bottom = spot.place.at().1 == 1;
    let r = corners(spot.template, size.1);
    let kind = super::bar_parts::kind(spot.material);
    let glass = glass::Plate::new(
        ui,
        Material::new(kind),
        backdrop,
        r,
        Theme::Dark,
        spot.scale,
    )?;
    glass.show_shadow(false)?;
    let (dx, dy, ox, oy) = if notch {
        (
            -2.0 * t::SHOULDER,
            r,
            t::SHOULDER,
            if bottom { 0.0 } else { -r },
        )
    } else {
        (0.0, 0.0, 0.0, 0.0)
    };
    glass.set_size(ui, size.0 + dx, size.1 + dy)?;
    glass.follow_size(ui)?;
    let gv = glass.visual();
    gv.SetOffset(Vector3 {
        X: ox,
        Y: oy,
        Z: 0.0,
    })?;
    let follow = ui.motion().expression(
        &format!("h.Size + Vector2({dx:.3}, {dy:.3})"),
        &[("h", &holder.cast::<CompositionObject>()?)],
    )?;
    gv.StartAnimation(&size_name(), &follow)?;
    holder.Children()?.InsertAtBottom(gv)?;
    let backing = backing(&glass, (size.0 + dx, size.1 + dy))?;

    let shared = Rc::new(RefCell::new(laid));
    let mut shoulders = Vec::new();
    if notch {
        for right in [false, true] {
            let (sx, sy) = (
                if right { 1.0 } else { 0.0 },
                if bottom { 1.0 } else { 0.0 },
            );
            let at = c.CreateShapeVisual()?;
            at.SetSize(Vector2 {
                X: t::SHOULDER + t::SHOULDER_OVER,
                Y: t::SHOULDER,
            })?;
            at.SetAnchorPoint(Vector2 { X: sx, Y: sy })?;
            at.SetRelativeOffsetAdjustment(Vector3 {
                X: sx,
                Y: sy,
                Z: 0.0,
            })?;
            holder.Children()?.InsertAtTop(&at)?;
            let fill = Material::new(kind).fallback(Theme::Dark);
            let fill = if solid {
                BG_OVERLAY.get(Theme::Dark)
            } else {
                fill
            };
            let geometry = c.CreatePathGeometry()?;
            let brush = c.CreateColorBrush()?;
            let sprite = c.CreateSpriteShapeWithGeometry(&geometry)?;
            sprite.SetFillBrush(&brush)?;
            at.Shapes()?.Append(&sprite)?;
            let edge = c.CreatePathGeometry()?;
            let edge_brush = c.CreateColorBrush()?;
            let line = c.CreateSpriteShapeWithGeometry(&edge)?;
            line.SetStrokeBrush(&edge_brush)?;
            at.Shapes()?.Append(&line)?;
            let shoulder = Shoulder {
                geometry,
                brush,
                edge,
                edge_brush,
                line,
                px: 1.0 / spot.scale,
                right,
                bottom,
                own: fill,
            };
            shoulder.draw(shared.borrow().h)?;
            shoulders.push(shoulder);
        }
    }

    let face_holder = c.CreateContainerVisual()?;
    face_holder.SetAnchorPoint(Vector2 { X: ax, Y: ay })?;
    face_holder.SetRelativeOffsetAdjustment(Vector3 {
        X: ax,
        Y: ay,
        Z: 0.0,
    })?;
    let (w, h) = {
        let laid = shared.borrow();
        (laid.w, laid.h)
    };
    face_holder.SetSize(Vector2 { X: w, Y: h })?;
    holder.Children()?.InsertAtTop(&face_holder)?;
    let fading = Animated::new(ui.motion(), &face_holder.cast::<Visual>()?)?;
    let drawing = {
        let (shared, text, scale) = (Rc::clone(&shared), ui.text()?, spot.scale);
        let first = shared.borrow().clone();
        Drawing::on(
            ui,
            spot.scale,
            &face_holder,
            (first.w, first.h),
            Box::new(move |dc, _| paint(dc, &shared.borrow(), &text, scale)),
        )?
    };
    super::theme::text_shadow(ui, drawing.visual(), backing.shows())?;
    Ok(Dressed {
        holder,
        moving,
        glass,
        follow,
        face: face_holder,
        fading,
        drawing,
        shoulders,
        backing,
        laid: shared,
        size,
    })
}

/// Whether a plate fixed at `place` growing from `from` to `to` (DIPs)
/// would show its new readings cut while it grows: by more than its
/// padding on the side that moves (both sides share a growth when it is
/// centred on that axis).
fn cuts(place: Place, from: (f32, f32), to: (f32, f32)) -> bool {
    let (ax, ay) = anchor(place);
    (to.0 - from.0) * ax.max(1.0 - ax) > t::PAD_X || (to.1 - from.1) * ay.max(1.0 - ay) > t::PAD_Y
}

/// How long (seconds) `spring`, released at rest, takes to go `share` of
/// its way.
pub fn reaches(spring: Spring, share: f32) -> f32 {
    let (mut lo, mut hi) = (0.0_f32, 1.0_f32);
    for _ in 0..24 {
        let mid = (lo + hi) / 2.0;
        if spring.progress(mid) >= share {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    hi
}

fn size_name() -> windows::core::HSTRING {
    windows::core::HSTRING::from("Size")
}

/// The plate shows `laid`: painted again, and moved to its new size.
fn resized(ui: &Rc<Ui>, laid: Laid) -> Result<()> {
    STATE.with(|s| -> Result<()> {
        let mut s = s.borrow_mut();
        let Some(p) = s.plate.as_mut() else {
            return Ok(());
        };
        let new = plate_size(&p.spot, &laid);
        let (dx, dy) = if p.spot.template == Template::Notch {
            (-2.0 * t::SHOULDER, t::NOTCH_RADIUS)
        } else {
            (0.0, 0.0)
        };
        // The scrim for what the new size shows; the face is painted below.
        let restyled = p.backing.set_sizes(&[(new.0 + dx, new.1 + dy)])?;
        let old = std::mem::replace(&mut *p.laid.borrow_mut(), laid.clone());
        p.face.SetSize(Vector2 {
            X: laid.w,
            Y: laid.h,
        })?;
        if (old.w, old.h) != (laid.w, laid.h) {
            p.drawing.resize_at(p.spot.scale, (laid.w, laid.h))?;
        }
        p.drawing.repaint()?;
        if old.h != laid.h || restyled {
            p.shoulders.iter().try_for_each(|s| s.draw(laid.h))?;
        }
        if new == p.size {
            return Ok(());
        }
        let from = p.size;
        p.size = new;
        if cuts(p.spot.place, from, new) {
            p.fading.opacity(0.0, None)?;
            p.fading
                .opacity_after(1.0, POP, reaches(MOVE, CONTENT_AT))?;
        }
        // The window as large as both while the plate moves, then the
        // plate's.
        let both = larger(&p.spot, from, new);
        if both != p.rect {
            p.window.set_bounds(both);
            p.rect = both;
        }
        p.moving.size(Vector2 { X: new.0, Y: new.1 }, Some(MOVE))?;
        if p.spot.template == Template::Island {
            p.glass.set_radius(ui, new.1 / 2.0)?;
        }
        p.glass.set_size(ui, new.0 + dx, new.1 + dy)?;
        p.glass.follow_size(ui)?;
        p.glass.visual().StartAnimation(&size_name(), &p.follow)?;
        // It may be still at once, while the state is held here: its own
        // size a turn later.
        let ui = Rc::downgrade(ui);
        p.moving.when_still(move || {
            if let Some(ui) = ui.upgrade() {
                let _ = ui.after(Duration::ZERO, rested);
            }
        });
        Ok(())
    })
}

/// The plate is still: its window is no larger than it.
fn rested() {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        if let Some(p) = s.plate.as_mut() {
            let exact = rect_for(&p.spot, p.size);
            if exact != p.rect && !p.moving.moving() {
                p.window.set_bounds(exact);
                p.rect = exact;
            }
        }
    });
}

/// Where a notch `h` high (DIPs) whose corners' radius is `r` has its
/// shoulder's curve, from the shoulder's outer end: where the curve leaves
/// the screen's edge, and how far from that edge it meets the plate. Where
/// the plate's side is straight for the shoulder's height, a quarter
/// circle ending on it; where the corner's curve leaves less (a notch of
/// one row: its `r.lg` is about its height), a circle as large meeting
/// the corner's curve where the two touch, so no gap opens between them.
fn shoulder_curve(h: f32, r: f32) -> (f32, f32) {
    let s = t::SHOULDER;
    let straight = h - r;
    if straight >= s {
        return (0.0, s);
    }
    // The two circles touch: their centres (the shoulder's s from the
    // edge, the corner's `straight`) are s + r apart.
    let apart = s + r;
    let down = s - straight;
    let across = (apart * apart - down * down).sqrt();
    (s + r - across, s - s * down / apart)
}

/// One of a notch's shoulders: a shape of the compositor's, drawn as the
/// plate is.
struct Shoulder {
    geometry: CompositionPathGeometry,
    brush: CompositionColorBrush,
    /// Its curve's line in high contrast, as the plate's outline goes on
    /// round it (a physical pixel; none otherwise).
    edge: CompositionPathGeometry,
    edge_brush: CompositionColorBrush,
    line: CompositionSpriteShape,
    px: f32,
    right: bool,
    bottom: bool,
    /// The plate's colour (high contrast takes the system's).
    own: Color,
}

impl Shoulder {
    /// Its shape for a notch `h` high, in the plate's colour now.
    fn draw(&self, h: f32) -> Result<()> {
        let outline = shoulder_outline(self.right, self.bottom, h)?;
        self.geometry
            .SetPath(&vanta_ui::glass::composition_path(&outline)?)?;
        self.brush
            .SetColor(vanta_ui::surface::ui_color(face::colours::plate(self.own)))?;
        let arc = shoulder_arc(self.right, self.bottom, h)?;
        self.edge
            .SetPath(&vanta_ui::glass::composition_path(&arc)?)?;
        self.edge_brush
            .SetColor(vanta_ui::surface::ui_color(face::colours::line()))?;
        let contrast = face::colours::high_contrast();
        self.line
            .SetStrokeThickness(if contrast { self.px } else { 0.0 })
    }
}

/// A Direct2D factory for this thread's shoulders.
fn d2d() -> Result<ID2D1Factory> {
    thread_local! {
        static FACTORY: std::cell::OnceCell<ID2D1Factory> = const { std::cell::OnceCell::new() };
    }
    FACTORY.with(|f| -> Result<ID2D1Factory> {
        if let Some(factory) = f.get() {
            return Ok(factory.clone());
        }
        // SAFETY: a factory for this thread's own geometry.
        let factory: ID2D1Factory =
            unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)? };
        Ok(f.get_or_init(|| factory).clone())
    })
}

/// A shoulder's curve alone, from the screen's edge to where it meets the
/// plate (`shoulder_curve`), in the shoulder's own frame.
fn shoulder_arc(right: bool, bottom: bool, h: f32) -> Result<ID2D1Geometry> {
    let s = t::SHOULDER;
    let w = s + t::SHOULDER_OVER;
    let r = t::NOTCH_RADIUS;
    let (start, reach) = shoulder_curve(h, r);
    let met = start + s * (s + r - start) / (s + r);
    let at = |x: f32, y: f32| Vector2 {
        X: if right { w - x } else { x },
        Y: if bottom { s - y } else { y },
    };
    // Clockwise on the screen for the top left one; each mirror turns it.
    let sweep = if right == bottom {
        D2D1_SWEEP_DIRECTION_CLOCKWISE
    } else {
        D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE
    };
    let factory = d2d()?;
    // SAFETY: geometry made on this thread; the sink is closed before the
    // path is used.
    unsafe {
        let path = factory.CreatePathGeometry()?;
        let sink = path.Open()?;
        sink.BeginFigure(at(start, 0.0), D2D1_FIGURE_BEGIN_HOLLOW);
        sink.AddArc(&D2D1_ARC_SEGMENT {
            point: at(met, reach),
            size: D2D_SIZE_F {
                width: s,
                height: s,
            },
            rotationAngle: 0.0,
            sweepDirection: sweep,
            arcSize: D2D1_ARC_SIZE_SMALL,
        });
        sink.EndFigure(D2D1_FIGURE_END_OPEN);
        sink.Close()?;
        path.cast()
    }
}

/// A shoulder: the curve from the screen's edge into the plate's side,
/// filled between them, and a strip over the plate's side (it hides the
/// plate's edge line where they join).
fn shoulder_outline(right: bool, bottom: bool, h: f32) -> Result<ID2D1Geometry> {
    let factory = d2d()?;
    let s = t::SHOULDER;
    let w = s + t::SHOULDER_OVER;
    let (start, reach) = shoulder_curve(h, t::NOTCH_RADIUS);
    // The circle's centre: `start` along the edge, its radius off it.
    let centre = Vector2 {
        X: if right { w - start } else { start },
        Y: if bottom { 0.0 } else { s },
    };
    let (left_x, right_x) = if right { (0.0, w - start) } else { (start, w) };
    let (top_y, bottom_y) = if bottom { (s - reach, s) } else { (0.0, reach) };
    // SAFETY: geometry made on this thread; the sink is closed before the
    // path is used.
    unsafe {
        let square = factory.CreateRectangleGeometry(&D2D_RECT_F {
            left: left_x,
            top: top_y,
            right: right_x,
            bottom: bottom_y,
        })?;
        let disc = factory.CreateEllipseGeometry(&D2D1_ELLIPSE {
            point: centre,
            radiusX: s,
            radiusY: s,
        })?;
        let path = factory.CreatePathGeometry()?;
        let sink = path.Open()?;
        square.CombineWithGeometry(
            &disc.cast::<ID2D1Geometry>()?,
            D2D1_COMBINE_MODE_EXCLUDE,
            None,
            0.05,
            &sink,
        )?;
        sink.Close()?;
        path.cast()
    }
}

/// Paints `laid` (DIPs) at `scale` physical pixels a DIP.
fn paint(dc: &ID2D1DeviceContext, laid: &Laid, text: &Text, scale: f32) -> Result<()> {
    let rtl = crate::i18n::is_arabic();
    for mark in &laid.marks {
        match mark {
            Mark::Text {
                text: s,
                kind,
                tone,
                x,
                base,
                ..
            } => {
                let l = layout(text, s, *kind, rtl)?;
                l.draw(
                    dc,
                    *x,
                    base - l.baseline(),
                    face::colours::text(*kind, *tone),
                )?;
            }
            Mark::Line { x, y, h, .. } => {
                // One physical pixel, on the pixel grid.
                let px = 1.0 / scale;
                let left = (x * scale).floor() / scale;
                // SAFETY: drawing calls on a context in BeginDraw.
                unsafe {
                    let brush = dc.CreateSolidColorBrush(
                        &vanta_ui::surface::d2d(face::colours::line()),
                        None,
                    )?;
                    dc.FillRectangle(
                        &D2D_RECT_F {
                            left,
                            top: *y,
                            right: left + px,
                            bottom: y + h,
                        },
                        &brush,
                    );
                }
            }
            Mark::Graph {
                x,
                y,
                w,
                h,
                points,
                tone,
            } => paint_graph(dc, (*x, *y, *w, *h), points, *tone)?,
        }
    }
    Ok(())
}

/// The frame time over the last minute: a line, a DIP a second from the
/// right, from its fastest frame at the bottom to its slowest at the top.
fn paint_graph(
    dc: &ID2D1DeviceContext,
    (x, y, w, h): (f32, f32, f32, f32),
    points: &[f32],
    tone: Tone,
) -> Result<()> {
    if points.len() < 2 {
        return Ok(());
    }
    let low = points.iter().copied().fold(f32::INFINITY, f32::min);
    let high = points.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    // A flat line in the middle when every frame took as long.
    let span = (high - low).max(1.0);
    let mid = (high + low) / 2.0;
    let (low, high) = if high - low < 1.0 {
        (mid - span / 2.0, mid + span / 2.0)
    } else {
        (low, high)
    };
    let step = w / 59.0;
    let n = points.len();
    let line: Vec<Vector2> = points
        .iter()
        .enumerate()
        .map(|(i, &v)| Vector2 {
            X: x + w - (n - 1 - i) as f32 * step,
            Y: y + h - (v - low) / (high - low) * h,
        })
        .collect();
    // SAFETY: drawing calls on a context in BeginDraw; the sink is closed
    // before its geometry is used.
    unsafe {
        let factory = dc.GetFactory()?;
        let path = factory.CreatePathGeometry()?;
        let sink = path.Open()?;
        sink.BeginFigure(line[0], D2D1_FIGURE_BEGIN_HOLLOW);
        sink.AddLines(&line[1..]);
        sink.EndFigure(D2D1_FIGURE_END_OPEN);
        sink.Close()?;
        let round = factory.CreateStrokeStyle(
            &D2D1_STROKE_STYLE_PROPERTIES {
                startCap: D2D1_CAP_STYLE_ROUND,
                endCap: D2D1_CAP_STYLE_ROUND,
                dashCap: D2D1_CAP_STYLE_ROUND,
                lineJoin: D2D1_LINE_JOIN_ROUND,
                miterLimit: 4.0,
                dashStyle: D2D1_DASH_STYLE_SOLID,
                dashOffset: 0.0,
            },
            None,
        )?;
        let brush =
            dc.CreateSolidColorBrush(&vanta_ui::surface::d2d(face::colours::graph(tone)), None)?;
        dc.DrawGeometry(&path, &brush, chart::LINE, &round);
    }
    Ok(())
}

/// The Overview's switch for the overlay (`Slot::Overlay`).
pub struct Feature;

impl super::overview::Feature for Feature {
    // Asked at each reading: what runs, not the settings file.
    fn is_on(&self) -> bool {
        on()
    }

    fn state(&self) -> String {
        let only_in_games = STATE.with(|s| s.borrow().config.in_games_only);
        crate::i18n::tr(match (on(), only_in_games) {
            (true, true) => "On, in games only",
            (true, false) => "On",
            (false, _) => "Off",
        })
        .to_owned()
    }

    fn set_on(&self, on: bool) {
        let turned = super::App::running().map_or(Ok(()), |app| app.set_overlay(on));
        if let Err(e) = turned {
            crate::log::error("overlay", &e);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spot(template: Template, place: Place) -> Spot {
        Spot {
            template,
            place,
            screen: RECT {
                left: 0,
                top: 0,
                right: 1920,
                bottom: 1080,
            },
            scale: 1.25,
            offset: [0, 0],
            material: vanta_core::bar_look::Glass::Solid,
        }
    }

    #[test]
    fn a_notch_hangs_from_the_middle_of_the_top() {
        let s = spot(Template::Notch, Place::Top);
        let r = rect_for(&s, (201.0, 30.0));
        // 201 × 1.25 = 251.25: 252 pixels, even, in the middle.
        assert_eq!(r.right - r.left, 252);
        assert_eq!(r.top, 0);
        assert_eq!(r.left, (1920 - 252) / 2);
        // A wider plate keeps the same middle.
        let wider = rect_for(&s, (215.0, 30.0));
        assert_eq!(wider.left + wider.right, r.left + r.right);
    }

    #[test]
    fn an_island_stands_off_the_edge_and_corners_keep_their_sides() {
        let island = rect_for(&spot(Template::Island, Place::Top), (100.0, 30.0));
        assert_eq!(island.top, (t::EDGE_GAP * 1.25).round() as i32);
        let corner = spot(Template::Corner, Place::BottomRight);
        let a = rect_for(&corner, (100.0, 40.0));
        let b = rect_for(&corner, (120.0, 40.0));
        assert_eq!(a.right, b.right);
        assert_eq!(a.bottom, b.bottom);
        assert_eq!(a.right, 1920 - (t::EDGE_GAP * 1.25).round() as i32);
        let left = spot(Template::Vertical, Place::Left);
        let a = rect_for(&left, (80.0, 100.0));
        let b = rect_for(&left, (90.0, 120.0));
        assert_eq!(a.left, b.left);
        assert_eq!(a.top + a.bottom, b.top + b.bottom);
    }

    #[test]
    fn the_offset_moves_it_and_the_screen_holds_it() {
        let mut s = spot(Template::Island, Place::TopLeft);
        s.offset = [40, 8];
        let r = rect_for(&s, (100.0, 30.0));
        assert_eq!(r.left, (t::EDGE_GAP * 1.25).round() as i32 + 50);
        assert_eq!(r.top, (t::EDGE_GAP * 1.25).round() as i32 + 10);
        s.offset = [-500, -500];
        let r = rect_for(&s, (100.0, 30.0));
        assert_eq!((r.left, r.top), (0, 0));
    }

    #[test]
    fn new_readings_wait_while_the_plate_would_show_them_cut() {
        // A digit more: the padding hides it on both sides of a centred
        // plate, not on the one side a corner's grows.
        let digit = t::PAD_X * 1.5;
        assert!(!cuts(Place::Top, (100.0, 30.0), (100.0 + digit, 30.0)));
        assert!(cuts(Place::TopLeft, (100.0, 30.0), (100.0 + digit, 30.0)));
        // A reading more, a row more, and never when it shrinks.
        assert!(cuts(Place::Top, (100.0, 30.0), (160.0, 30.0)));
        assert!(cuts(Place::Left, (100.0, 40.0), (100.0, 60.0)));
        assert!(!cuts(Place::Top, (160.0, 30.0), (100.0, 30.0)));
        // They come back once 60 % of the way is done: within the move.
        let at = reaches(MOVE, CONTENT_AT);
        assert!(at > 0.0 && at < 1.0 && MOVE.progress(at) >= CONTENT_AT);
    }

    #[test]
    fn a_shoulder_meets_the_notch_s_side_or_its_corner_without_a_gap() {
        let s = t::SHOULDER;
        // A side straight for the shoulder's height: a quarter circle.
        assert_eq!(shoulder_curve(40.0, t::NOTCH_RADIUS), (0.0, s));
        // One row (about 21 high under a corner of 20): the shoulder's
        // circle touches the corner's at the point it reaches.
        let (h, r) = (21.0, t::NOTCH_RADIUS);
        let (start, reach) = shoulder_curve(h, r);
        assert!(start > 0.0 && start < s && reach > 0.0 && reach < s);
        // The shoulder's circle: centre (start, s); the corner's: (s + r,
        // h - r), the plate's side at s. The met point is on both.
        let x = start + s * ((s + r - start) / (s + r));
        let on = |cx: f32, cy: f32, rad: f32| ((x - cx).hypot(reach - cy) - rad).abs() < 1e-3;
        assert!(on(start, s, s) && on(s + r, h - r, r), "({x}, {reach})");
        // It reaches no further than its strip over the plate.
        assert!(x <= s + t::SHOULDER_OVER);
    }

    #[test]
    fn a_bar_spans_the_screen() {
        let s = spot(Template::Bar, Place::Bottom);
        let laid = Laid {
            w: 300.0,
            h: t::BAR_HEIGHT,
            marks: Vec::new(),
        };
        let size = plate_size(&s, &laid);
        let r = rect_for(&s, size);
        assert_eq!((r.left, r.right), (0, 1920));
        assert_eq!(r.bottom, 1080);
        assert_eq!(r.bottom - r.top, 30);
    }

    #[test]
    fn while_the_plate_moves_the_window_holds_both_sizes() {
        let s = spot(Template::Notch, Place::Top);
        let both = larger(&s, (200.0, 30.0), (180.0, 34.0));
        assert_eq!(both, rect_for(&s, (200.0, 34.0)));
    }

    #[test]
    fn low_impact_hides_the_plate_while_the_game_holds_the_pointer() {
        assert!(!shows(Compat::LowImpact, false, || true));
        assert!(shows(Compat::LowImpact, false, || false));
        // The shortcut's three seconds.
        assert!(shows(Compat::LowImpact, true, || true));
        assert!(shows(Compat::Topmost, false, || true));
        assert!(!shows(Compat::Off, true, || false));
    }

    #[test]
    fn the_rule_the_check_tries_stands_over_the_games_own() {
        let mut o = Overlay::default();
        o.set_compat("game.exe", Compat::LowImpact);
        assert_eq!(rule(None, &o, "game.exe"), Compat::LowImpact);
        assert_eq!(rule(Some(Compat::Topmost), &o, "game.exe"), Compat::Topmost);
        assert_eq!(
            rule(Some(Compat::LowImpact), &o, "b.exe"),
            Compat::LowImpact
        );
        assert_eq!(rule(None, &o, "b.exe"), Compat::Topmost);
    }

    #[test]
    fn a_game_is_set_to_low_impact_only_when_the_plate_composes_its_frames() {
        use PresentMode::*;
        assert_eq!(
            learned(HardwareIndependentFlip, ComposedFlip),
            Compat::LowImpact
        );
        assert_eq!(
            learned(HardwareLegacyFlip, ComposedCopyGpu),
            Compat::LowImpact
        );
        assert_eq!(learned(ComposedFlip, ComposedFlip), Compat::Topmost);
        assert_eq!(
            learned(HardwareIndependentFlip, HardwareComposedIndependentFlip),
            Compat::Topmost
        );
        assert_eq!(learned(Unknown, ComposedFlip), Compat::Topmost);
    }

    #[test]
    fn the_readings_thread_reads_only_what_the_plate_shows() {
        let o = Overlay {
            metrics: vec![Metric::Cpu, Metric::Ram],
            ..Overlay::default()
        };
        let n = needs(&o);
        assert!(!n.frames && !n.hardware.any() && !n.processes && !n.drives);
        assert!(n.cpu && n.memory && !n.gpu && !n.network);
        let o = Overlay {
            metrics: vec![Metric::Fps, Metric::GpuTemp],
            ..Overlay::default()
        };
        let n = needs(&o);
        assert!(n.frames && !n.processes);
        // Of the graphics card, only its temperature is asked for; nothing
        // of the processor's or the battery.
        let h = n.hardware;
        assert!(h.gpu.temp && !h.gpu.power && !h.gpu.memory && !h.gpu.load && !h.gpu.fan);
        assert!(!h.gpu.clocks && !h.cpu && !h.battery);
        // Only in games: the game must be known.
        let o = Overlay {
            metrics: vec![Metric::Cpu],
            in_games_only: true,
            ..Overlay::default()
        };
        assert!(needs(&o).frames);
    }
}
