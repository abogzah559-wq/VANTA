//! The bar's minimise effect (`04` S1.9): a window goes into its app's
//! button when it is minimised, and comes back out of it when the bar
//! restores it. By default as Windows 11 does it (the look's
//! [`Minimise::Windows`]): it shrinks toward the button and fades
//! ([`genie::shrunk`]), while Windows animates windows when they minimise
//! (its own setting). Or the genie ([`Minimise::Genie`], macOS's). Neither
//! with reduced motion (`02` §5).
//!
//! A port of Muelle 0.1.34's `apps/dock/src/flight.rs` and
//! `apps/dock/src/flight/sharp.rs` (MIT), whose reasons hold here:
//!
//! Windows cannot deform another app's window, Windows 11 ignores the
//! shell's minimise-target hint, and it tells of a minimise only once the
//! window is gone: what is put up then comes a frame late, and what is made
//! then (a copy, its strips) some five. So the effect is got ready while the
//! window is still there, as the mouse goes down on what will minimise it,
//! the window's own button ([`pressed`]) or the bar's ([`get_ready`]):
//!
//! 1. a live DWM thumbnail is laid exactly over the window, which changes
//!    nothing on the screen ([`StandIn`]);
//! 2. a worker prints it: the window as it shows, without what lies over it
//!    (8-50 ms, by its size);
//! 3. the copy is drawn once, still, under the stand-in, by the effect's
//!    visuals: one that will shrink, or thin strips that will follow the
//!    genie's curves ([`vanta_core::genie`]);
//! 4. the window goes: the stand-in with it, and the visuals move.
//!
//! A press that minimises nothing takes it all away again. A window
//! minimised without one (a key, its own program) gets the same from the
//! moment Windows tells of it: it sits there until its copy is drawn, and a
//! frame that falls in the 2-5 ms before its stand-in is up does without.
//!
//! The compositor runs the effect: the shrinking copy with springs
//! (`m.move`); the strips with expression animations that read two shared
//! values, `bend` and `shift`, which are key-frame animations (placing some
//! 300 strips from the UI thread every frame made the compositor skip
//! frames, Muelle measured).
//!
//! To restore, the same plays backwards from a half-size copy kept while
//! the window is minimised (a [`Snapshot`]); the real window is restored
//! underneath once it is at full size, and a full-size copy shows over it
//! while it repaints, then fades into it, so what changed in the window
//! meanwhile does not jump. A window that was not minimised with the effect
//! has no copy: it gets Windows' transitions back and restores with them.
//!
//! Everything lives on a transparent overlay window under the bar that
//! exists only while the effect runs. Windows' own transitions are off for
//! the windows the bar shows while the effect is on: they start before
//! anyone hears of the minimise and cannot be stopped. That costs those
//! windows Windows' open, close and maximise animations meanwhile. They are
//! given back when the effect is off, when the bar goes, and by the guard
//! if VANTA dies ([`Held::Transitions`]).
//!
//! On a bar at the screen's top the genie runs in a frame turned half a
//! turn ([`Turn`]): the window flows "down" into its button in that frame,
//! which the overlay shows turned. A rotation, never a mirror.
//!
//! `#![allow(unsafe_code)]`: the overlay's window, and the state of the
//! windows and the mouse, are Win32 calls.
#![allow(unsafe_code)]

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::io::Cursor;
use std::ops::Deref;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use vanta_core::bar_look::Minimise;
use vanta_core::genie::{self, Edges, Genie};
use vanta_core::guard::Held;
use vanta_shell::tasks::Model;
use vanta_shell::{launcher, screen, tracker};
use vanta_ui::motion::Animated;
use vanta_ui::surface::Surface;
use vanta_ui::tokens::motion::MOVE;
use vanta_ui::widgets::picture::{draw_pixels, Pixels};
use vanta_ui::Ui;
use windows::core::{h, Interface, Result, HSTRING};
use windows::Foundation::{Size, TimeSpan};
use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::System::WinRT::Composition::ICompositorDesktopInterop;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON, VK_RBUTTON};
use windows::Win32::UI::WindowsAndMessaging::{
    DestroyWindow, GetAncestor, GetCursorPos, GetWindowLongPtrW, IsIconic, IsWindowVisible,
    SendMessageTimeoutW, GA_ROOT, GWL_STYLE, SMTO_ABORTIFHUNG, WM_NCHITTEST, WS_MINIMIZEBOX,
};
use windows::UI::Composition::{
    CompositionPropertySet, CompositionStretch, Compositor, ContainerVisual,
    Desktop::DesktopWindowTarget, SpriteVisual,
};
use windows_numerics::{Matrix3x2, Matrix4x4, Vector2, Vector3};

use super::bar_stand::{self, intersect, is_empty, Press, StandIn};

/// Screen rows per strip: the edge of the funnel steps by at most a few
/// pixels.
const STRIP_ROWS: u32 = 3;
const MAX_STRIPS: u32 = 400;
/// Samples of the bend and slide curves handed to the compositor, which
/// joins them at the display's refresh.
const KEYFRAMES: u32 = 30;
/// Extra source rows each strip draws below itself: strips sit at
/// fractional positions while they fly, and overlapping the next one (same
/// pixels) leaves no seam between their edges.
const OVERLAP_ROWS: f32 = 1.0;
/// How long the genie lasts, minimising or restoring (Muelle's default
/// speed).
const GENIE_SECONDS: f32 = 0.35;
/// What was got ready goes once the button has been up this long with the
/// window still there (a busy program takes its time; the stand-in over it
/// is live); a window the bar was clicked to minimise has this long to go.
const LET_GO: Duration = Duration::from_millis(600);
const TO_GO: Duration = Duration::from_secs(1);
/// The bar minimises the window this long after the click at the latest,
/// its effect ready or not.
const READY_BY: Duration = Duration::from_millis(200);
/// How long a program is waited for to say what is under the mouse, ms.
const ANSWER: u32 = 30;
/// How often a running effect is looked at: about a frame.
const TICK: Duration = Duration::from_millis(16);
/// How long the last frame of a restore stays up, so the real window has
/// certainly appeared and painted underneath it (a maximised File Explorer
/// shows blank for some 150 ms after its restore, Muelle measured).
const SETTLE: Duration = Duration::from_millis(250);
/// A stalled copy is given up, and so is a stalled effect.
const CAPTURE_TIMEOUT: Duration = Duration::from_millis(750);
const FLIGHT_TIMEOUT: Duration = Duration::from_secs(2);
/// One copy at a time: a stalled GDI call cannot be cancelled.
static CAPTURE_BUSY: AtomicBool = AtomicBool::new(false);

struct CapturePermit;

impl CapturePermit {
    fn acquire() -> Option<Self> {
        CAPTURE_BUSY
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .ok()
            .map(|_| Self)
    }
}

impl Drop for CapturePermit {
    fn drop(&mut self) {
        CAPTURE_BUSY.store(false, Ordering::Release);
    }
}

/// Where an app's button is: its icon (screen pixels), the bar's window,
/// the bar's screen, and whether the bar is at the screen's top.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Slot {
    pub icon: RECT,
    pub bar: isize,
    pub screen: RECT,
    pub top: bool,
}

/// What a minimised window looked like, to bring it back out of its
/// button: half the resolution each way (a quarter of the memory; the
/// softness does not show in motion).
pub struct Snapshot {
    image: Rc<Pixels>,
    /// Where the window was, screen pixels.
    window: RECT,
    /// The copy is turned half a turn (a genie into a bar at the top).
    turned: bool,
    /// The same at full resolution, compressed, for the restore's last
    /// frame; none when it was not ready in time.
    sharp: Option<Arc<[u8]>>,
}

/// The genie's frame on a bar at the screen's top: the overlay (`width` x
/// `height` pixels) turned half a turn, so the window flows up into the
/// bar as it flows down into a bar at the bottom.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Turn {
    top: bool,
    width: f32,
    height: f32,
}

impl Turn {
    fn new(top: bool, screen: RECT) -> Self {
        Self {
            top,
            width: (screen.right - screen.left) as f32,
            height: (screen.bottom - screen.top) as f32,
        }
    }

    /// Overlay-local edges in the frame.
    fn edges(self, local: Edges) -> Edges {
        if !self.top {
            return local;
        }
        Edges {
            left: self.width - local.right,
            right: self.width - local.left,
            top: self.height - local.bottom,
            bottom: self.height - local.top,
        }
    }

    /// The frame shown in the overlay (row vectors, as Composition's).
    fn matrix(self) -> Option<Matrix4x4> {
        self.top.then(|| Matrix4x4 {
            M11: -1.0,
            M22: -1.0,
            M33: 1.0,
            M41: self.width,
            M42: self.height,
            M44: 1.0,
            ..Matrix4x4::default()
        })
    }

    /// Turns the overlay's root into the frame.
    fn apply(self, root: &ContainerVisual) -> Result<()> {
        if let Some(matrix) = self.matrix() {
            root.SetTransformMatrix(matrix)?;
        }
        Ok(())
    }

    /// A copy of the window as it reads in the frame.
    fn image(self, mut image: Pixels) -> Pixels {
        if self.top {
            let pixels = image.bgra.len() / 4;
            for i in 0..pixels / 2 {
                let j = pixels - 1 - i;
                for c in 0..4 {
                    image.bgra.swap(i * 4 + c, j * 4 + c);
                }
            }
        }
        image
    }
}

struct Piece {
    visual: SpriteVisual,
    /// First source row and row count, in copy pixels.
    top: f32,
    rows: f32,
}

/// What the worker hands over: the copy (turned for a genie at the top),
/// or none when it could not be made.
type Shot = Option<Arc<Pixels>>;

/// The effect's first frame, under the stand-in.
struct Drawn {
    /// The genie's strips read it.
    drive: Option<CompositionPropertySet>,
    /// The copy that will shrink, Windows' way.
    still: Option<SpriteVisual>,
}

enum Phase {
    /// The stand-in shows. A worker copies it and the effect's first frame
    /// is drawn under it; the effect starts once that is up and the window
    /// is gone.
    Standing {
        /// None once the copy is here.
        shot: Option<Receiver<Shot>>,
        drawn: Option<Drawn>,
        /// The first frame is on the screen.
        up: Rc<Cell<bool>>,
    },
    Flying {
        /// The compositor's animations have ended.
        done: Rc<Cell<bool>>,
        /// Kept alive: the strips' animations read it.
        _drive: Option<CompositionPropertySet>,
        _moving: Option<Animated>,
    },
    /// A restore is at full size and waits for the real window.
    Settling { until: Instant },
    /// The real window is there, and the copy over it fades into it.
    Fading {
        done: Rc<Cell<bool>>,
        _fade: Animated,
    },
}

/// A window that is still there, its effect got ready.
struct Coming {
    /// Its whole rectangle: when that changes, it is not being minimised.
    place: RECT,
    /// When a button of the mouse was last seen down.
    held: Instant,
    /// The bar was clicked to minimise it, then; and whether Windows has
    /// been asked to.
    clicked: Option<(Instant, bool)>,
}

impl Coming {
    /// Whether it is still waited for at `now`, `place` its rectangle now
    /// (none: it is minimised, which Windows is about to tell).
    fn goes_on(&self, place: Option<RECT>, now: Instant) -> bool {
        let time = match self.clicked {
            Some((at, _)) => now.saturating_duration_since(at) < TO_GO,
            None => now.saturating_duration_since(self.held) < LET_GO,
        };
        time && place.is_none_or(|place| place == self.place)
    }

    /// Whether Windows is to be asked to minimise it now: the bar was
    /// clicked, and the effect is `ready` or has been waited for enough.
    fn is_due(&self, ready: bool, now: Instant) -> bool {
        matches!(self.clicked, Some((at, false))
            if ready || now.saturating_duration_since(at) >= READY_BY)
    }
}

/// The window the effect is drawn on.
struct Overlay(HWND);

impl Drop for Overlay {
    fn drop(&mut self) {
        // SAFETY: our own window, destroyed once.
        unsafe {
            let _ = DestroyWindow(self.0);
        }
    }
}

/// One window going into its button or coming out of it.
pub struct Flight {
    /// The window minimised or restored.
    pub hwnd: isize,
    ui: Rc<Ui>,
    shape: Minimise,
    /// When it started: to be made ready, then to move.
    created_at: Instant,
    foreground: isize,
    /// None once the window is gone.
    coming: Option<Coming>,
    /// A minimise's stand-in, out of sight once the effect moves.
    stand: Option<StandIn>,
    phase: Phase,
    overlay: Overlay,
    /// Kept alive: it owns the overlay's visual tree.
    _target: DesktopWindowTarget,
    root: ContainerVisual,
    /// The frame the genie runs in, and the window's screen rectangle.
    turn: Turn,
    source: RECT,
    genie: Genie,
    /// Out of the button instead of into it.
    restoring: bool,
    /// The real window is still to be restored (restores only).
    restore_pending: bool,
    /// A minimise's half-size copy, made on the worker once the effect has
    /// its own, and the one that came.
    halving: Option<Receiver<Option<Pixels>>>,
    half: Option<Pixels>,
    /// A minimise's full-size copy, compressed on the worker after the
    /// half-size one.
    packing: Option<Receiver<Option<Arc<[u8]>>>>,
    /// A restore's full-size copy, unpacked on a worker while it plays.
    unpacking: Option<Receiver<Option<Pixels>>>,
    /// The copies drawn, kept while they show.
    pictures: Vec<Surface>,
}

/// Averages each 2×2 block of pixels into one.
fn halved(image: &Pixels) -> Pixels {
    let (width, height) = ((image.width / 2).max(1), (image.height / 2).max(1));
    let stride = image.width as usize * 4;
    let mut bgra = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height as usize {
        // The last row or column of a one-pixel-wide image pairs with
        // itself.
        let upper = (y * 2).min(image.height as usize - 1) * stride;
        let lower = (y * 2 + 1).min(image.height as usize - 1) * stride;
        for x in 0..width as usize {
            let left = (x * 2).min(image.width as usize - 1) * 4;
            let right = (x * 2 + 1).min(image.width as usize - 1) * 4;
            for channel in 0..4 {
                let sum = u16::from(image.bgra[upper + left + channel])
                    + u16::from(image.bgra[upper + right + channel])
                    + u16::from(image.bgra[lower + left + channel])
                    + u16::from(image.bgra[lower + right + channel]);
                bgra.push((sum / 4) as u8);
            }
        }
    }
    Pixels {
        width,
        height,
        bgra,
    }
}

/// `image` compressed without loss, its bytes (BGRA) stored as they are.
fn pack(image: &Pixels) -> Option<Arc<[u8]>> {
    use image::codecs::png::{CompressionType, FilterType, PngEncoder};
    use image::ImageEncoder;
    let mut bytes = Vec::new();
    let encoder =
        PngEncoder::new_with_quality(&mut bytes, CompressionType::Fast, FilterType::Adaptive);
    encoder
        .write_image(
            &image.bgra,
            image.width,
            image.height,
            image::ExtendedColorType::Rgba8,
        )
        .ok()?;
    Some(bytes.into())
}

/// The image [`pack`] compressed.
fn unpack(bytes: &[u8]) -> Option<Pixels> {
    let decoded = image::ImageReader::with_format(Cursor::new(bytes), image::ImageFormat::Png)
        .decode()
        .ok()?
        .into_rgba8();
    Some(Pixels {
        width: decoded.width(),
        height: decoded.height(),
        bgra: decoded.into_raw(),
    })
}

/// Unpacks `bytes` on a worker; the image (or none) arrives on the
/// receiver.
fn unpack_later(bytes: Arc<[u8]>) -> Option<Receiver<Option<Pixels>>> {
    let (sender, receiver) = channel();
    thread::Builder::new()
        .name("vanta-bar-copy".into())
        .spawn(move || {
            let _ = sender.send(unpack(&bytes));
        })
        .ok()?;
    Some(receiver)
}

/// The window the effect is drawn on, with the root of its visuals.
fn create_overlay(
    compositor: &Compositor,
    screen: RECT,
) -> Option<(Overlay, DesktopWindowTarget, ContainerVisual)> {
    let overlay = Overlay(bar_stand::create_window(screen)?);
    let tree = || -> Result<(DesktopWindowTarget, ContainerVisual)> {
        // SAFETY: `overlay` is the live window made above.
        let target = unsafe {
            compositor
                .cast::<ICompositorDesktopInterop>()?
                .CreateDesktopWindowTarget(overlay.0, true)?
        };
        let root = compositor.CreateContainerVisual()?;
        root.SetRelativeSizeAdjustment(Vector2 { X: 1.0, Y: 1.0 })?;
        target.SetRoot(&root)?;
        Ok((target, root))
    };
    let (target, root) = tree().ok()?;
    Some((overlay, target, root))
}

/// `image` drawn once on a surface of its size, pixel for pixel.
fn picture(ui: &Ui, image: impl Deref<Target = Pixels> + 'static) -> Result<Surface> {
    let size = Size {
        Width: image.width as f32,
        Height: image.height as f32,
    };
    ui.surfaces().create(
        size,
        1.0,
        Box::new(move |dc, size| draw_pixels(dc, &image, (0.0, 0.0, size.Width, size.Height))),
    )
}

/// Cuts the picture `surface` (`image` pixels) into the strips of a window
/// `window_height` pixels tall.
fn cut(
    compositor: &Compositor,
    root: &ContainerVisual,
    surface: &Surface,
    image: (u32, u32),
    window_height: u32,
) -> Result<Vec<Piece>> {
    let surface = surface.brush().Surface()?;
    let count = (window_height / STRIP_ROWS).clamp(1, MAX_STRIPS);
    // A full-size copy is cut on whole rows, so the first frame matches the
    // screen exactly; a reduced one on fractions, so every strip is
    // stretched by the same amount.
    let exact = image.1 == window_height;
    let row = |index: u32| {
        let row = index as f32 * image.1 as f32 / count as f32;
        if exact {
            row.floor()
        } else {
            row
        }
    };
    let children = root.Children()?;
    (0..count)
        .map(|index| {
            let (top, rows) = (row(index), row(index + 1) - row(index));
            let brush = compositor.CreateSurfaceBrushWithSurface(&surface)?;
            brush.SetStretch(CompositionStretch::None)?;
            brush.SetHorizontalAlignmentRatio(0.0)?;
            brush.SetVerticalAlignmentRatio(0.0)?;
            // This strip's first row at the top of its visual.
            brush.SetTransformMatrix(Matrix3x2::translation(0.0, -top))?;
            // The visual has the strip's own size; its animated scale
            // squeezes it into place.
            let visual = compositor.CreateSpriteVisual()?;
            visual.SetSize(Vector2 {
                X: image.0 as f32,
                Y: rows + OVERLAP_ROWS,
            })?;
            visual.SetBrush(&brush)?;
            children.InsertAtTop(&visual)?;
            Ok(Piece { visual, top, rows })
        })
        .collect()
}

/// Ties every strip to two shared values, `bend` and `shift`, set to the
/// first frame (the window, or the button when `reverse`); the strips stay
/// still until [`launch`] animates them. The expressions are
/// [`Genie::frame`] written for the compositor: a strip's top is its
/// resting row plus `shift`, its bottom stops at the button, and its sides
/// follow the cosine funnel scaled by `bend`.
fn bind(
    compositor: &Compositor,
    genie: &Genie,
    pieces: &[Piece],
    image: (f32, f32),
    reverse: bool,
) -> Result<CompositionPropertySet> {
    let (window, slot) = (genie.window, genie.slot);
    let travel = (slot.bottom - window.top).max(0.0);
    let at = |progress: f32| if reverse { 1.0 - progress } else { progress };

    let drive = compositor.CreatePropertySet()?;
    drive.InsertScalar(h!("bend"), Genie::bend(at(0.0)))?;
    drive.InsertScalar(h!("shift"), Genie::slide(at(0.0)) * travel)?;

    // How far along the funnel the middle of the strip is, eased by a
    // cosine.
    let curve = format!(
        "((1 - Cos(3.14159265 * Clamp(((y0 + Min(y1, {bottom:.3} - d.shift)) * 0.5 + d.shift - ({top:.3})) / {span:.3}, 0, 1))) * 0.5 * d.bend)",
        bottom = slot.bottom,
        top = window.top,
        span = (slot.top - window.top).max(1.0),
    );
    let offset = format!(
        "Vector3(({left:.3}) + ({shrink:.3}) * {curve}, y0 + d.shift, 0)",
        left = window.left,
        shrink = slot.left - window.left,
    );
    let scale = format!(
        "Vector3((({width:.3}) + ({narrow:.3}) * {curve}) / {source:.3}, Max(Min(y1, {bottom:.3} - d.shift) - y0, 0) / rows, 1)",
        width = window.right - window.left,
        narrow = (slot.right - slot.left) - (window.right - window.left),
        source = image.0,
        bottom = slot.bottom,
    );
    let offset = compositor.CreateExpressionAnimationWithExpression(&HSTRING::from(offset))?;
    let scale = compositor.CreateExpressionAnimationWithExpression(&HSTRING::from(scale))?;
    offset.SetReferenceParameter(h!("d"), &drive)?;
    scale.SetReferenceParameter(h!("d"), &drive)?;

    // Screen rows per source row.
    let stretch = (window.bottom - window.top) / image.1;
    for piece in pieces {
        let y0 = window.top + piece.top * stretch;
        let y1 = y0 + piece.rows * stretch;
        // Each start takes a copy of the animation with these values.
        offset.SetScalarParameter(h!("y0"), y0)?;
        offset.SetScalarParameter(h!("y1"), y1)?;
        scale.SetScalarParameter(h!("y0"), y0)?;
        scale.SetScalarParameter(h!("y1"), y1)?;
        scale.SetScalarParameter(h!("rows"), piece.rows)?;
        piece.visual.StartAnimation(h!("Offset"), &offset)?;
        piece.visual.StartAnimation(h!("Scale"), &scale)?;
    }
    Ok(drive)
}

/// Starts the genie bound by [`bind`]: the compositor animates `bend` and
/// `shift` over [`GENIE_SECONDS`].
fn launch(
    compositor: &Compositor,
    genie: &Genie,
    drive: &CompositionPropertySet,
    reverse: bool,
) -> Result<()> {
    let travel = (genie.slot.bottom - genie.window.top).max(0.0);
    let at = |progress: f32| if reverse { 1.0 - progress } else { progress };
    let linear = compositor.CreateLinearEasingFunction()?;
    let duration = TimeSpan {
        Duration: (GENIE_SECONDS * 1e7) as i64,
    };
    let animate = |name: &HSTRING, curve: fn(f32) -> f32, amount: f32| -> Result<()> {
        let animation = compositor.CreateScalarKeyFrameAnimation()?;
        animation.SetDuration(duration)?;
        for step in 0..=KEYFRAMES {
            let progress = step as f32 / KEYFRAMES as f32;
            animation.InsertKeyFrameWithEasingFunction(
                progress,
                curve(at(progress)) * amount,
                &linear,
            )?;
        }
        drive.StartAnimation(name, &animation)
    };
    animate(h!("bend"), Genie::bend, 1.0)?;
    animate(h!("shift"), Genie::slide, travel)
}

/// Nothing is drawn below the button: strips vanish as they enter it.
fn clip_at_slot(
    compositor: &Compositor,
    root: &ContainerVisual,
    genie: &Genie,
    turn: Turn,
) -> Result<()> {
    let below = turn.height - genie.slot.bottom;
    let clip = compositor.CreateInsetClipWithInsets(0.0, 0.0, 0.0, below.max(0.0))?;
    root.SetClip(&clip)
}

/// A copy (`surface`, `image` pixels) shown at `from` that moves to `to`
/// with `m.move`, its opacity from `fade.0` to `fade.1`: Windows 11's
/// minimise, or its restore the other way.
fn shrink(
    ui: &Ui,
    root: &ContainerVisual,
    surface: &Surface,
    window: Edges,
    (from, to): (Edges, Edges),
    fade: (f32, f32),
) -> Result<Animated> {
    let visual = copy(ui, root, surface, window, from, fade.0)?;
    fly(ui, &visual, window, to, fade.1)
}

/// Where and how large a copy of `window` shows at `e`: its offset and
/// scale.
fn place(window: Edges, e: Edges) -> (Vector3, Vector3) {
    let (w, h) = (window.right - window.left, window.bottom - window.top);
    (
        Vector3 {
            X: e.left,
            Y: e.top,
            Z: 0.0,
        },
        Vector3 {
            X: (e.right - e.left) / w.max(1.0),
            Y: (e.bottom - e.top) / h.max(1.0),
            Z: 1.0,
        },
    )
}

/// A copy of `window` (`surface`) shown at `at` with `opacity`, still.
fn copy(
    ui: &Ui,
    root: &ContainerVisual,
    surface: &Surface,
    window: Edges,
    at: Edges,
    opacity: f32,
) -> Result<SpriteVisual> {
    let compositor = ui.compositor();
    let brush = compositor.CreateSurfaceBrushWithSurface(&surface.brush().Surface()?)?;
    brush.SetStretch(CompositionStretch::Fill)?;
    let visual = compositor.CreateSpriteVisual()?;
    let (w, h) = (window.right - window.left, window.bottom - window.top);
    visual.SetSize(Vector2 { X: w, Y: h })?;
    visual.SetBrush(&brush)?;
    let (offset, scale) = place(window, at);
    visual.SetOffset(offset)?;
    visual.SetScale(scale)?;
    visual.SetOpacity(opacity)?;
    root.Children()?.InsertAtTop(&visual)?;
    Ok(visual)
}

/// `visual`, a copy of `window`, moves to `to` with `m.move`, its opacity
/// to `opacity`.
fn fly(ui: &Ui, visual: &SpriteVisual, window: Edges, to: Edges, opacity: f32) -> Result<Animated> {
    let moving = Animated::new(ui.motion(), &visual.cast()?)?;
    let (offset, scale) = place(window, to);
    moving.offset(offset, Some(MOVE))?;
    moving.scale(scale, Some(MOVE))?;
    moving.opacity(opacity, Some(MOVE))?;
    Ok(moving)
}

fn local(rect: RECT, screen: RECT) -> Edges {
    Edges {
        left: (rect.left - screen.left) as f32,
        top: (rect.top - screen.top) as f32,
        right: (rect.right - screen.left) as f32,
        bottom: (rect.bottom - screen.top) as f32,
    }
}

impl Flight {
    /// Lays the stand-in of a window that is being minimised where it is
    /// (`whole`, the whole window, invisible borders included), or where it
    /// was when it is gone already (`coming` none), and starts copying it;
    /// the effect goes into the button in `slot` once both the copy is
    /// drawn and the window is gone. `frame` bounds what shows of it (the
    /// work area for a maximised window).
    fn start(
        ui: &Rc<Ui>,
        hwnd: isize,
        (whole, frame): (RECT, RECT),
        slot: Slot,
        shape: Minimise,
        coming: Option<Coming>,
    ) -> Option<Self> {
        let screen = slot.screen;
        let turn = Turn::new(slot.top && shape == Minimise::Genie, screen);
        let capture_permit = CapturePermit::acquire()?;
        let poster = ui.poster().ok()?;
        // The effect runs on the bar's screen only.
        let stand = StandIn::lay(hwnd, whole, intersect(frame, screen), coming.is_none())?;
        let source = stand.shown();
        let (overlay, target, root) = create_overlay(ui.compositor(), screen)?;
        turn.apply(&root).ok()?;
        // SAFETY: a plain query; 0 for a window that is gone.
        let dpi = unsafe { GetDpiForWindow(HWND(hwnd as *mut _)) };
        let scale = dpi.max(96) as f32 / 96.0;
        // A window in its own size has round corners; maximised, it has not.
        let round = frame == whole;
        let window = stand.window().0 as isize;
        let size = (source.right - source.left, source.bottom - source.top);
        let (sender, shot) = channel::<Shot>();
        let (halve, halving) = channel();
        let (packed, packing) = channel();
        thread::Builder::new()
            .name("vanta-bar-capture".into())
            .spawn(move || {
                let image = screen::print(window, size)
                    .or_else(|| screen::capture(source))
                    .map(|i| {
                        let mut image = Pixels {
                            width: i.width,
                            height: i.height,
                            bgra: i.bgra,
                        };
                        if round {
                            bar_stand::clear_corners(&mut image, scale);
                        }
                        Arc::new(turn.image(image))
                    });
                drop(capture_permit);
                let _ = sender.send(image.clone());
                poster.post_quiet(look);
                // After the effect has its copy, so it does not wait.
                let _ = halve.send(image.as_deref().map(halved));
                let _ = packed.send(image.and_then(|i| pack(&i)));
            })
            .ok()?;
        let flight = Self {
            hwnd,
            ui: Rc::clone(ui),
            shape,
            created_at: Instant::now(),
            foreground: tracker::foreground_window(),
            coming,
            stand: Some(stand),
            phase: Phase::Standing {
                shot: Some(shot),
                drawn: None,
                up: Rc::default(),
            },
            overlay,
            _target: target,
            root,
            turn,
            source,
            genie: Genie {
                window: turn.edges(local(source, screen)),
                slot: turn.edges(local(slot.icon, screen)),
            },
            restoring: false,
            restore_pending: false,
            halving: Some(halving),
            half: None,
            packing: Some(packing),
            unpacking: None,
            pictures: Vec::new(),
        };
        // Without the clip the genie still works: strips would only show a
        // little past the button.
        if shape == Minimise::Genie {
            let _ = clip_at_slot(ui.compositor(), &flight.root, &flight.genie, turn);
        }
        Some(flight)
    }

    /// Brings a minimised window out of its button in `slot` back to where
    /// `snapshot` was taken. The caller restores the real window when
    /// [`Flight::take_restore`] says so.
    fn restore(
        ui: &Rc<Ui>,
        hwnd: isize,
        snapshot: &Snapshot,
        slot: Slot,
        shape: Minimise,
    ) -> Option<Self> {
        let screen = slot.screen;
        let genie_shape = shape == Minimise::Genie;
        // A copy turned for another bar (it moved meanwhile, or the shape
        // changed) would come out wrong: the window just comes back.
        let source = intersect(snapshot.window, screen);
        if is_empty(source) || snapshot.turned != (genie_shape && slot.top) {
            return None;
        }
        let turn = Turn::new(snapshot.turned, screen);
        let compositor = ui.compositor();
        let (overlay, target, root) = create_overlay(compositor, screen)?;
        let genie = Genie {
            window: turn.edges(local(source, screen)),
            slot: turn.edges(local(slot.icon, screen)),
        };
        let image = Rc::clone(&snapshot.image);
        let size = (image.width, image.height);
        let done = Rc::new(Cell::new(false));
        let flying = (|| -> Result<(Surface, Option<CompositionPropertySet>, Option<Animated>)> {
            turn.apply(&root)?;
            let surface = picture(ui, image)?;
            let finished = Rc::clone(&done);
            let mut drive = None;
            let mut moving = None;
            ui.motion().batch(
                || {
                    if genie_shape {
                        clip_at_slot(compositor, &root, &genie, turn)?;
                        let height = (genie.window.bottom - genie.window.top) as u32;
                        let pieces = cut(compositor, &root, &surface, size, height)?;
                        let d = bind(
                            compositor,
                            &genie,
                            &pieces,
                            (size.0 as f32, size.1 as f32),
                            true,
                        )?;
                        launch(compositor, &genie, &d, true)?;
                        drive = Some(d);
                    } else {
                        let small = genie::shrunk(genie.window, genie.slot);
                        moving = Some(shrink(
                            ui,
                            &root,
                            &surface,
                            genie.window,
                            (small, genie.window),
                            (0.0, 1.0),
                        )?);
                    }
                    Ok(())
                },
                move || finished.set(true),
            )?;
            Ok((surface, drive, moving))
        })();
        let (surface, drive, moving) = flying.ok()?;
        let flight = Self {
            hwnd,
            ui: Rc::clone(ui),
            shape,
            created_at: Instant::now(),
            foreground: tracker::foreground_window(),
            coming: None,
            stand: None,
            phase: Phase::Flying {
                done,
                _drive: drive,
                _moving: moving,
            },
            overlay,
            _target: target,
            root,
            turn,
            source,
            genie,
            restoring: true,
            restore_pending: true,
            halving: None,
            half: None,
            packing: None,
            unpacking: snapshot.sharp.clone().and_then(unpack_later),
            pictures: vec![surface],
        };
        bar_stand::show_under(flight.overlay.0, HWND(slot.bar as *mut _)).ok()?;
        Some(flight)
    }

    /// Moves the effect on; `false` once it has ended (or cannot go on).
    fn step(&mut self, now: Instant) -> bool {
        if self.coming.is_none() {
            let elapsed = now.saturating_duration_since(self.created_at);
            let standing = matches!(self.phase, Phase::Standing { .. });
            if elapsed >= FLIGHT_TIMEOUT || (standing && elapsed >= CAPTURE_TIMEOUT) {
                // A window that was to come back does so without the effect.
                return false;
            }
        }
        match &self.phase {
            Phase::Standing { .. } => self.stand(now),
            // The compositor runs the effect; only its end is ours.
            Phase::Flying { done, .. } => {
                if !done.get() {
                    return true;
                }
                if !self.restoring {
                    // Its half-size copy may still be on its way.
                    return !self.has_half();
                }
                self.phase = Phase::Settling {
                    until: now + SETTLE,
                };
                self.show_sharp();
                true
            }
            Phase::Settling { until } => {
                let settling = now < *until;
                // A copy still being unpacked replaces the reduced one late.
                self.show_sharp();
                settling || self.fade().is_ok()
            }
            Phase::Fading { done, .. } => !done.get(),
        }
    }

    /// The stand-in is up: what comes next, once it can.
    fn stand(&mut self, now: Instant) -> bool {
        let Phase::Standing { shot, up, .. } = &mut self.phase else {
            return true;
        };
        let up = up.get();
        match shot.as_ref().map(Receiver::try_recv) {
            None | Some(Err(TryRecvError::Empty)) => {}
            Some(Ok(Some(image))) => {
                *shot = None;
                if self.draw(image).is_err() {
                    return false;
                }
            }
            Some(_) => return false,
        }
        match &mut self.coming {
            Some(coming) => {
                if mouse_held() {
                    coming.held = now;
                }
                coming.goes_on(place_of(self.hwnd), now)
            }
            None => !up || self.take_off().is_ok(),
        }
    }

    /// The window is gone: the effect starts when it is ready.
    fn gone(&mut self) {
        if self.coming.take().is_some() {
            self.created_at = Instant::now();
        }
    }

    /// Whether its first frame is up and its window still there.
    fn is_ready(&self) -> bool {
        self.coming.is_some() && matches!(&self.phase, Phase::Standing { up, .. } if up.get())
    }

    /// `true`, once, when Windows is to be asked to minimise the window the
    /// bar was clicked for: the effect is ready, or will not be.
    fn take_minimise(&mut self, finished: bool, now: Instant) -> bool {
        let ready = finished || self.is_ready();
        let Some(coming) = &mut self.coming else {
            return false;
        };
        let due = coming.is_due(ready, now);
        if let (true, Some((_, asked))) = (due, &mut coming.clicked) {
            *asked = true;
        }
        due
    }

    /// A restore that waits belongs to the click that asked for it: once
    /// another app is in front, it is stale.
    fn is_current(&self, foreground: isize) -> bool {
        activation_is_current(self.restoring, self.foreground, self.hwnd, foreground)
    }

    /// `true`, once, when the real window is to be restored: the restore
    /// is at full size, or has ended early.
    fn take_restore(&mut self, finished: bool) -> bool {
        let due = finished || matches!(self.phase, Phase::Settling { .. });
        due && std::mem::take(&mut self.restore_pending)
    }

    /// Whether the worker is through with the half-size copy.
    fn has_half(&mut self) -> bool {
        match self.halving.as_ref().map(Receiver::try_recv) {
            Some(Err(TryRecvError::Empty)) => return false,
            Some(Ok(half)) => self.half = half,
            None | Some(Err(TryRecvError::Disconnected)) => {}
        }
        self.halving = None;
        true
    }

    /// The copy of a window just minimised, to restore it with the effect.
    fn take_snapshot(&mut self) -> Option<Snapshot> {
        let turned = self.turn.top;
        let sharp = self
            .packing
            .take()
            .and_then(|packing| packing.try_recv().ok().flatten());
        self.half.take().map(|image| Snapshot {
            image: Rc::new(image),
            window: self.source,
            turned,
            sharp,
        })
    }

    /// Puts the full-size copy over the effect once it is unpacked, at the
    /// window's full size: the restore's last frame, which stays while the
    /// real window repaints, must not look soft.
    fn show_sharp(&mut self) {
        let Some(unpacking) = &self.unpacking else {
            return;
        };
        let image = match unpacking.try_recv() {
            Ok(Some(image)) => image,
            Err(TryRecvError::Empty) => return,
            Ok(None) | Err(TryRecvError::Disconnected) => {
                self.unpacking = None;
                return;
            }
        };
        self.unpacking = None;
        let window = self.genie.window;
        let shown = (|| -> Result<Surface> {
            let surface = picture(&self.ui, Rc::new(image))?;
            let compositor = self.ui.compositor();
            let brush = compositor.CreateSurfaceBrushWithSurface(&surface.brush().Surface()?)?;
            brush.SetStretch(CompositionStretch::Fill)?;
            let visual = compositor.CreateSpriteVisual()?;
            visual.SetOffset(Vector3 {
                X: window.left,
                Y: window.top,
                Z: 0.0,
            })?;
            visual.SetSize(Vector2 {
                X: window.right - window.left,
                Y: window.bottom - window.top,
            })?;
            visual.SetBrush(&brush)?;
            self.root.Children()?.InsertAtTop(&visual)?;
            Ok(surface)
        })();
        // Without it the reduced copy stays.
        if let Ok(surface) = shown {
            self.pictures.push(surface);
        }
    }

    /// Draws the effect's first frame, the window where it is, under the
    /// stand-in.
    fn draw(&mut self, image: Arc<Pixels>) -> Result<()> {
        let size = (image.width, image.height);
        let surface = picture(&self.ui, image)?;
        let window = self.genie.window;
        let first = if self.shape == Minimise::Genie {
            let compositor = self.ui.compositor();
            let pieces = cut(compositor, &self.root, &surface, size, size.1)?;
            let size = (size.0 as f32, size.1 as f32);
            Drawn {
                drive: Some(bind(compositor, &self.genie, &pieces, size, false)?),
                still: None,
            }
        } else {
            let still = copy(&self.ui, &self.root, &surface, window, window, 1.0)?;
            Drawn {
                drive: None,
                still: Some(still),
            }
        };
        self.pictures.push(surface);
        let (Phase::Standing { drawn, up, .. }, Some(stand)) = (&mut self.phase, &self.stand)
        else {
            return Ok(());
        };
        *drawn = Some(first);
        bar_stand::show_under(self.overlay.0, stand.window())?;
        let up = Rc::clone(up);
        self.ui.when_shown(move || {
            up.set(true);
            look();
        })
    }

    /// The window is gone and its copy is up: the stand-in goes, and the
    /// copy into the button. (Out of sight only: taking it apart costs a
    /// third of a frame, which the motion would wait for.)
    fn take_off(&mut self) -> Result<()> {
        if let Some(stand) = &self.stand {
            stand.hide();
        }
        let Phase::Standing { drawn, .. } = &mut self.phase else {
            return Ok(());
        };
        let Some(Drawn { drive, still }) = drawn.take() else {
            return Ok(());
        };
        let done = Rc::new(Cell::new(false));
        let finished = Rc::clone(&done);
        let (ui, genie) = (&self.ui, &self.genie);
        let mut moving = None;
        ui.motion().batch(
            || {
                if let Some(drive) = &drive {
                    launch(ui.compositor(), genie, drive, false)?;
                }
                if let Some(still) = &still {
                    let small = genie::shrunk(genie.window, genie.slot);
                    moving = Some(fly(ui, still, genie.window, small, 0.0)?);
                }
                Ok(())
            },
            move || finished.set(true),
        )?;
        self.created_at = Instant::now();
        self.phase = Phase::Flying {
            done,
            _drive: drive,
            _moving: moving,
        };
        Ok(())
    }

    /// The copy over the restored window fades into it.
    fn fade(&mut self) -> Result<()> {
        let done = Rc::new(Cell::new(false));
        let finished = Rc::clone(&done);
        let fade = Animated::new(self.ui.motion(), &self.root.cast()?)?;
        self.ui
            .motion()
            .batch(|| fade.opacity(0.0, Some(MOVE)), move || finished.set(true))?;
        self.phase = Phase::Fading { done, _fade: fade };
        Ok(())
    }
}

/// Where `hwnd` is, the whole window; none once it is minimised. A window
/// that has gone or is hidden is nowhere it was.
fn place_of(hwnd: isize) -> Option<RECT> {
    let window = HWND(hwnd as *mut _);
    // SAFETY: plain queries.
    let (iconic, seen) = unsafe {
        (
            IsIconic(window).as_bool(),
            IsWindowVisible(window).as_bool(),
        )
    };
    if iconic {
        return None;
    }
    let there = tracker::screen_rect(hwnd).filter(|_| seen);
    Some(there.map_or_else(RECT::default, |(place, _)| place))
}

/// Whether a button of the mouse is down.
fn mouse_held() -> bool {
    // SAFETY: plain queries.
    [VK_LBUTTON, VK_RBUTTON]
        .iter()
        .any(|key| unsafe { GetAsyncKeyState(i32::from(key.0)) } < 0)
}

fn activation_is_current(
    restoring: bool,
    requested_from: isize,
    target: isize,
    foreground: isize,
) -> bool {
    // Minimising hands the focus to the next app. Only a restore that
    // waits could take it back, and is given up on that switch.
    !restoring || foreground == 0 || foreground == requested_from || foreground == target
}

/// The effect's state on the bar's thread.
#[derive(Default)]
struct State {
    flight: Option<Flight>,
    /// Copies of the windows minimised with the effect.
    snapshots: Vec<(isize, Snapshot)>,
    /// The windows whose transitions are off, and whether the guard knows.
    calmed: Vec<isize>,
    held: bool,
    /// Where each window was last seen while not maximised.
    last_rects: HashMap<isize, RECT>,
    ticking: bool,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
}

/// The look's effect, when it runs now: Windows 11's while Windows
/// animates windows when they minimise, the genie always; neither with
/// reduced motion.
fn effect() -> Option<Minimise> {
    let ui = Ui::current()?;
    if ui.motion().reduced() {
        return None;
    }
    match super::bar_parts::current().minimise {
        Minimise::Windows => tracker::min_animate().then_some(Minimise::Windows),
        Minimise::Genie => Some(Minimise::Genie),
    }
}

/// Notes where `hwnd` is on screen; a maximised window forgets it (its
/// rectangle then comes from the work area).
fn remember(s: &mut State, hwnd: isize) {
    match tracker::screen_rect(hwnd) {
        Some((rect, false)) => {
            s.last_rects.insert(hwnd, rect);
        }
        Some((_, true)) => {
            s.last_rects.remove(&hwnd);
        }
        None => {}
    }
}

/// `hwnd` moved, or is about to be minimised by the bar: where it is now.
pub fn note(hwnd: isize) {
    STATE.with(|s| remember(&mut s.borrow_mut(), hwnd));
}

/// The windows are as `model` says: their places noted, their transitions
/// off while the effect is on (given back when it is off), and what was
/// kept for closed windows forgotten.
pub fn sync(model: &Model) {
    let windows: Vec<isize> = model.windows().map(|w| w.hwnd).collect();
    let on = effect().is_some();
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.last_rects.retain(|h, _| windows.contains(h));
        s.snapshots.retain(|(h, _)| windows.contains(h));
        s.calmed.retain(|h| windows.contains(h));
        for &hwnd in &windows {
            remember(&mut s, hwnd);
        }
        if on {
            calm(&mut s, &windows);
        } else {
            give_back(&mut s);
        }
    });
}

/// Turns Windows' transitions off for `windows`: the guard first, or
/// nothing would give them back.
fn calm(s: &mut State, windows: &[isize]) {
    let fresh: Vec<isize> = windows
        .iter()
        .filter(|h| !s.calmed.contains(h))
        .copied()
        .collect();
    if fresh.is_empty() {
        return;
    }
    if !s.held {
        match crate::guarded::get().map(|g| g.hold(Held::Transitions)) {
            Some(Ok(())) => s.held = true,
            Some(Err(why)) => {
                crate::log::error("bar", &why);
                return;
            }
            None => return,
        }
    }
    for hwnd in fresh {
        tracker::set_transitions(hwnd, false);
        s.calmed.push(hwnd);
    }
}

/// Gives every window its transitions back, and forgets the copies.
fn give_back(s: &mut State) {
    for hwnd in s.calmed.drain(..) {
        tracker::set_transitions(hwnd, true);
    }
    s.snapshots.clear();
    if std::mem::take(&mut s.held) {
        if let Some(g) = crate::guarded::get() {
            if let Err(why) = g.release(&Held::Transitions) {
                crate::log::error("bar", &why);
            }
        }
    }
}

/// The bar goes: the effect stops and every window gets its transitions
/// back.
pub fn stop() {
    let flight = STATE.with(|s| {
        let mut s = s.borrow_mut();
        give_back(&mut s);
        s.last_rects.clear();
        s.flight.take()
    });
    drop(flight);
}

/// Starts `hwnd`'s effect, its window still there (`coming`) or gone.
fn start(s: &mut State, hwnd: isize, coming: bool) -> bool {
    let (Some(shape), Some(ui)) = (effect(), Ui::current()) else {
        return false;
    };
    // One at a time (minimising every window at once would copy each); what
    // was only got ready makes room. Only windows whose transitions are off.
    if s.flight.as_ref().is_some_and(|f| f.coming.is_some()) {
        s.flight = None;
    }
    if s.flight.is_some() || !s.calmed.contains(&hwnd) {
        return false;
    }
    let (place, coming) = if coming {
        let place = tracker::rect_now(hwnd);
        let coming = place.map(|(place, _)| Coming {
            place,
            held: Instant::now(),
            clicked: None,
        });
        (place, coming)
    } else {
        let last = s.last_rects.get(&hwnd).copied();
        (tracker::rect_before_minimize(hwnd, last), None)
    };
    let Some((whole, frame)) = place else {
        return false;
    };
    let Some(slot) = super::bar_apps::slot_of(hwnd, frame) else {
        return false;
    };
    if tracker::foreground_is_fullscreen(slot.screen) {
        return false;
    }
    s.flight = Flight::start(&ui, hwnd, (whole, frame), slot, shape, coming);
    s.flight.is_some()
}

/// `hwnd`, in front, may be minimised in a moment: its effect is got ready.
/// Whether it is.
pub fn get_ready(hwnd: isize) -> bool {
    let (ready, started) = STATE.with(|s| {
        let mut s = s.borrow_mut();
        if let Some(f) = s.flight.as_ref().filter(|f| f.hwnd == hwnd) {
            return (f.coming.is_some(), false);
        }
        let started = start(&mut s, hwnd, true);
        (started, started)
    });
    if started {
        tick_soon();
    }
    ready
}

/// A button of the mouse went down in `hwnd`, a window or a part of one:
/// where that may minimise it, its effect is got ready.
pub fn pressed(hwnd: isize) {
    if effect().is_none() {
        return;
    }
    let mut at = POINT::default();
    // SAFETY: plain queries.
    let window = unsafe {
        let _ = GetCursorPos(&mut at);
        GetAncestor(HWND(hwnd as *mut _), GA_ROOT)
    };
    let root = window.0 as isize;
    if root != tracker::foreground_window() || !STATE.with(|s| s.borrow().calmed.contains(&root)) {
        return;
    }
    let Some(shows) = tracker::visible_rect(root) else {
        return;
    };
    let position = ((at.y as u32 & 0xFFFF) << 16 | (at.x as u32 & 0xFFFF)) as isize;
    let mut hit = 0usize;
    // SAFETY: a question every window answers, given up after a moment.
    let (answered, dpi, style) = unsafe {
        let answered = SendMessageTimeoutW(
            window,
            WM_NCHITTEST,
            WPARAM(0),
            LPARAM(position),
            SMTO_ABORTIFHUNG,
            ANSWER,
            Some(&mut hit),
        );
        (
            answered.0 != 0,
            GetDpiForWindow(window),
            GetWindowLongPtrW(window, GWL_STYLE) as u32,
        )
    };
    let press = Press {
        at,
        window: shows,
        scale: dpi.max(96) as f32 / 96.0,
        has_button: style & WS_MINIMIZEBOX.0 != 0,
    };
    if press.could_minimise(answered.then_some(hit as u32)) {
        get_ready(root);
    }
}

/// The user begins to move or size `hwnd`: it is not being minimised, and
/// what stands over it would stay behind.
pub fn moving(hwnd: isize) {
    let flight = STATE.with(|s| {
        let mut s = s.borrow_mut();
        let ready = |f: &Flight| f.hwnd == hwnd && f.coming.is_some();
        s.flight.take_if(|f| ready(f))
    });
    drop(flight);
}

/// The bar was clicked to minimise `hwnd`: Windows is asked to once its
/// effect is ready (most often it is, since the press).
pub fn minimize(hwnd: isize) {
    note(hwnd);
    if !get_ready(hwnd) {
        launcher::minimize(&[hwnd]);
        return;
    }
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        if let Some(coming) = s.flight.as_mut().and_then(|f| f.coming.as_mut()) {
            coming.clicked = Some((Instant::now(), false));
        }
    });
    look();
}

/// `hwnd` was minimised: its copy goes into its button.
pub fn minimizing(hwnd: isize) {
    let started = STATE.with(|s| {
        let mut s = s.borrow_mut();
        if let Some(f) = s.flight.as_mut().filter(|f| f.hwnd == hwnd) {
            f.gone();
            return false;
        }
        start(&mut s, hwnd, false)
    });
    if started {
        tick_soon();
    }
    look();
}

/// The bar brings `hwnd` forward: a window minimised with the effect comes
/// out of its button with it, and is restored at full size (`true`). One
/// without a copy gets Windows' transitions back first, to restore with
/// them (`false`: the caller restores it).
pub fn restore(hwnd: isize) -> bool {
    // SAFETY: A read-only query.
    if !unsafe { IsIconic(HWND(hwnd as *mut _)) }.as_bool() {
        return false;
    }
    let (shape, ui) = (effect(), Ui::current());
    let started = STATE.with(|s| {
        let mut s = s.borrow_mut();
        let Some(i) = s.snapshots.iter().position(|(h, _)| *h == hwnd) else {
            if s.calmed.contains(&hwnd) {
                tracker::set_transitions(hwnd, true);
                s.calmed.retain(|h| *h != hwnd);
            }
            return false;
        };
        let (Some(shape), Some(ui)) = (shape, ui.as_ref()) else {
            return false;
        };
        if s.flight.as_ref().is_some_and(|f| f.coming.is_some()) {
            s.flight = None;
        }
        if s.flight.is_some() {
            return false;
        }
        let snapshot = &s.snapshots[i].1;
        let Some(slot) = super::bar_apps::slot_of(hwnd, snapshot.window) else {
            return false;
        };
        let Some(flight) = Flight::restore(ui, hwnd, snapshot, slot, shape) else {
            return false;
        };
        s.snapshots.remove(i);
        s.flight = Some(flight);
        true
    });
    if started {
        tick_soon();
    }
    started
}

/// The effect is looked at about every frame while it runs.
fn tick_soon() {
    let first = STATE.with(|s| !std::mem::replace(&mut s.borrow_mut().ticking, true));
    if first {
        tick_again();
    }
}

fn tick_again() {
    if Ui::current().is_none_or(|ui| ui.after(TICK, tick).is_err()) {
        STATE.with(|s| s.borrow_mut().ticking = false);
    }
}

fn tick() {
    look();
    let going = STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.ticking = s.flight.is_some();
        s.ticking
    });
    if going {
        tick_again();
    }
}

/// Moves the effect on, if one runs: every tick, and whenever something it
/// waits for has happened.
fn look() {
    let foreground = tracker::foreground_window();
    let now = Instant::now();
    let (minimise, restore, ended) = STATE.with(|s| {
        let mut s = s.borrow_mut();
        let Some(flight) = s.flight.as_mut() else {
            return (None, None, None);
        };
        let hwnd = flight.hwnd;
        // Another app came forward meanwhile: the restore is given up.
        let stale = !flight.is_current(foreground);
        let going = !stale && flight.step(now);
        let minimise = flight.take_minimise(!going, now).then_some(hwnd);
        let restore = (!stale && flight.take_restore(!going)).then_some(hwnd);
        if going {
            return (minimise, restore, None);
        }
        let mut flight = s.flight.take();
        if let Some(snapshot) = flight.as_mut().and_then(Flight::take_snapshot) {
            s.snapshots.retain(|(h, _)| *h != hwnd);
            s.snapshots.push((hwnd, snapshot));
        }
        (minimise, restore, flight)
    });
    if let Some(hwnd) = minimise {
        launcher::minimize(&[hwnd]);
    }
    if let Some(hwnd) = restore {
        launcher::activate(&[hwnd]);
    }
    // Its windows go once the state is let go.
    drop(ended);
}

/// Whether an effect runs now, and how many windows have a copy (tests).
pub fn running() -> (bool, usize) {
    STATE.with(|s| {
        let s = s.borrow();
        (s.flight.is_some(), s.snapshots.len())
    })
}

/// The window whose effect is ready before it is minimised (tests).
pub fn readied() -> Option<isize> {
    STATE.with(|s| {
        let s = s.borrow();
        s.flight.as_ref().filter(|f| f.is_ready()).map(|f| f.hwnd)
    })
}

/// The windows whose transitions are off now (tests).
pub fn calmed() -> Vec<isize> {
    STATE.with(|s| s.borrow().calmed.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What was got ready waits for its window only while it can still be
    /// minimised, and the bar's click asks for it once.
    #[test]
    fn a_window_got_ready_is_waited_for_while_it_can_still_go() {
        let at = Instant::now();
        let ms = Duration::from_millis;
        let place = rect(0, 0, 800, 600);
        let coming = |clicked| Coming {
            place,
            held: at,
            clicked,
        };
        let pressed = coming(None);
        assert!(pressed.goes_on(Some(place), at + ms(100)));
        // Gone, and about to be told so.
        assert!(pressed.goes_on(None, at + ms(100)));
        // Moved, maximised, closed, or let go of without going.
        assert!(!pressed.goes_on(Some(rect(0, 0, 1920, 1080)), at + ms(100)));
        assert!(!pressed.goes_on(Some(place), at + LET_GO));
        assert!(!pressed.is_due(true, at + ms(100)), "nobody asked");

        let clicked = coming(Some((at, false)));
        assert!(clicked.goes_on(Some(place), at + LET_GO));
        assert!(!clicked.goes_on(Some(place), at + TO_GO));
        assert!(clicked.is_due(true, at));
        assert!(!clicked.is_due(false, at + ms(50)));
        assert!(clicked.is_due(false, at + READY_BY));
        assert!(!coming(Some((at, true))).is_due(true, at + READY_BY));
    }

    fn edges(left: f32, top: f32, right: f32, bottom: f32) -> Edges {
        Edges {
            left,
            top,
            right,
            bottom,
        }
    }

    fn rect(left: i32, top: i32, right: i32, bottom: i32) -> RECT {
        RECT {
            left,
            top,
            right,
            bottom,
        }
    }

    /// Shown through `matrix`, the frame puts every point back where it was
    /// on screen, and the button (at the top) is "below" the window in it.
    #[test]
    fn a_turned_frame_maps_back_to_the_screen_and_flows_toward_a_bar_at_the_top() {
        let screen = rect(0, 0, 1920, 1080);
        let window = edges(600.0, 200.0, 1400.0, 800.0);
        let turn = Turn::new(true, screen);
        let m = turn.matrix().unwrap_or_default();
        let show = |x: f32, y: f32| (x * m.M11 + y * m.M21 + m.M41, x * m.M12 + y * m.M22 + m.M42);
        let frame = turn.edges(window);
        for (x, y) in [show(frame.left, frame.top), show(frame.right, frame.bottom)] {
            assert!(x == window.left || x == window.right, "{x}");
            assert!(y == window.top || y == window.bottom, "{y}");
        }
        let slot = turn.edges(edges(900.0, 4.0, 940.0, 44.0));
        assert!(slot.top > frame.bottom, "the button is past the window");
        assert!(frame.right <= turn.width && slot.bottom <= turn.height);
        // At the bottom nothing turns.
        let bottom = Turn::new(false, screen);
        assert_eq!(bottom.edges(window), window);
        assert!(bottom.matrix().is_none());
    }

    #[test]
    fn a_turned_copy_keeps_every_pixel_once() {
        // 3x2, each pixel's blue its index.
        let image = Pixels {
            width: 3,
            height: 2,
            bgra: (0..6u8).flat_map(|i| [i, 0, 0, 255]).collect(),
        };
        let screen = rect(0, 0, 1920, 1080);
        let turned = Turn::new(true, screen).image(image.clone());
        assert_eq!((turned.width, turned.height), (3, 2));
        let seen: Vec<u8> = turned.bgra.chunks(4).map(|px| px[0]).collect();
        assert_eq!(seen, vec![5, 4, 3, 2, 1, 0]);
        assert_eq!(Turn::new(false, screen).image(image.clone()), image);
    }

    #[test]
    fn minimising_keeps_its_copy_when_the_focus_passes_to_the_next_window() {
        assert!(activation_is_current(false, 10, 10, 20));
    }

    #[test]
    fn restoring_cannot_take_the_focus_back_after_the_user_switches_apps() {
        assert!(!activation_is_current(true, 10, 30, 20));
        assert!(activation_is_current(true, 10, 30, 10));
        assert!(activation_is_current(true, 10, 30, 30));
        assert!(activation_is_current(true, 10, 30, 0));
    }

    #[test]
    fn restore_pixels_average_each_block_and_keep_alpha() {
        let image = Pixels {
            width: 2,
            height: 2,
            bgra: vec![
                0, 10, 20, 255, 20, 30, 40, 255, 40, 50, 60, 255, 60, 70, 80, 255,
            ],
        };
        let reduced = halved(&image);
        assert_eq!((reduced.width, reduced.height), (1, 1));
        assert_eq!(reduced.bgra, [30, 40, 50, 255]);
    }

    #[test]
    fn restore_pixels_accept_a_single_pixel_window() {
        let image = Pixels {
            width: 1,
            height: 1,
            bgra: vec![1, 2, 3, 255],
        };
        assert_eq!(halved(&image), image);
    }

    #[test]
    fn a_packed_window_comes_back_byte_for_byte() {
        let (width, height) = (37, 5);
        let image = Pixels {
            width,
            height,
            bgra: (0..width * height * 4)
                .map(|i| (i * 7 % 256) as u8)
                .collect(),
        };
        let packed = pack(&image).expect("packed");
        assert!(packed.len() < image.bgra.len() * 2);
        assert_eq!(unpack(&packed), Some(image));
    }
}
