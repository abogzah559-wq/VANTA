//! Glass (`02` §3): five materials (Clear, Frosted, Liquid, Satin,
//! Smoked) and Solid, for every surface that offers glass.
//!
//! A [`Plate`] is one such surface: a shadow, the material and its edge,
//! and a container for what the surface shows. The material is one
//! composition effect brush over what is behind it: blur, saturation, the
//! tint over that, grain over that. Each brush is made once per material,
//! parameters and backdrop, and shared by every plate that uses them
//! ([`Glass`]). What is behind is the window's own content inside a
//! window ([`Backdrop::Window`]) or what is behind the window for a
//! top-level glass window ([`Backdrop::Host`], with
//! [`crate::Window::use_host_backdrop`]).
//!
//! - The edge and the highlights are drawn once per radius with Direct2D
//!   and stretched by nine-grid brushes; Clear's edge, a gradient from top
//!   to bottom, is a gradient brush masked by such a stroke so it runs
//!   evenly at any height.
//! - Liquid's lens rim is a second backdrop sprite over the glass, clipped
//!   to a band along the border, that lets 8 % more light through. `02`
//!   also has the band magnify what is behind it (×1.06, ×1.10 hovered,
//!   ×1.03 pressed); Windows cannot transform a backdrop: it refuses a
//!   transform of the backdrop itself, ignores one after a blur, refuses
//!   one after other effects, shows nothing of a backdrop inside a layer,
//!   and its desktop compositor fails (again and again, while the brush
//!   lives) on a graph with an animatable transform matrix over a
//!   backdrop. So the band only brightens.
//! - The two shadow layers are drop shadows of the plate's shape, cut away
//!   under the plate: glass would otherwise show its own shadow through
//!   itself.
//! - Without a backdrop (transparency effects off, energy saver on, a
//!   remote session, no graphics card that draws the screen) every glass shows its tint at 92 % instead, and in
//!   Windows' high contrast every plate is the system's window colour with
//!   no glass and no shadow ([`State`]); plates follow when that changes.
//!
//! `#![allow(unsafe_code)]`: Direct2D drawing, the geometry interop
//! interface and two Win32 queries.
#![allow(unsafe_code)]

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::{Rc, Weak};

use windows::core::{implement, IInspectable, Interface, Ref, Result, HSTRING};
use windows::Foundation::{EventHandler, Size, TypedEventHandler};
use windows::Graphics::{IGeometrySource2D, IGeometrySource2D_Impl};
use windows::System::Power::{EnergySaverStatus, PowerManager};
use windows::Win32::Foundation::E_NOTIMPL;
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_BEGIN_HOLLOW,
    D2D1_FIGURE_END_CLOSED, D2D1_FIGURE_END_OPEN, D2D1_GRADIENT_STOP, D2D1_PIXEL_FORMAT,
    D2D_RECT_F, D2D_SIZE_F, D2D_SIZE_U,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1DeviceContext, ID2D1Factory, ID2D1Geometry, ID2D1LinearGradientBrush,
    ID2D1RenderTarget, D2D1_ARC_SEGMENT, D2D1_ARC_SIZE_SMALL,
    D2D1_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR, D2D1_BITMAP_PROPERTIES,
    D2D1_COMBINE_MODE_EXCLUDE, D2D1_EXTEND_MODE_CLAMP, D2D1_FACTORY_TYPE_SINGLE_THREADED,
    D2D1_GAMMA_2_2, D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES, D2D1_ROUNDED_RECT,
    D2D1_SWEEP_DIRECTION_CLOCKWISE, D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::{
    GetSysColor, COLOR_GRAYTEXT, COLOR_HIGHLIGHT, COLOR_WINDOW, COLOR_WINDOWTEXT,
};
use windows::Win32::System::WinRT::Graphics::Direct2D::{
    IGeometrySource2DInterop, IGeometrySource2DInterop_Impl,
};
use windows::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};
use windows::Win32::UI::WindowsAndMessaging::{
    GetSystemMetrics, SystemParametersInfoW, SM_REMOTESESSION, SPI_GETHIGHCONTRAST,
    SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
};
use windows::UI::Composition::{
    CompositionBrush, CompositionCapabilities, CompositionEffectBrush, CompositionEffectFactory,
    CompositionNineGridBrush, CompositionObject, CompositionPath, CompositionPathGeometry,
    CompositionRoundedRectangleGeometry, CompositionStretch, Compositor, ContainerVisual,
    LayerVisual, SpriteVisual,
};
use windows::UI::ViewManagement::UISettings;
use windows_numerics::{Vector2, Vector3};

use crate::effects::{self, Mode};
use crate::surface::{d2d, ui_color, Surface};
use crate::tokens::glass::{
    Edge, Highlight, Knob, Recipe, CLEAR, FALLBACK_OPACITY, FROSTED, LENS_BAND, LENS_LIGHT, LIQUID,
    SATIN, SMOKED,
};
use crate::tokens::shadow::{self, AMBIENT, CONTACT};
use crate::tokens::{
    contrast, set_system, Color, System, Theme, BG_BASE, BG_OVERLAY, BLACK, LINE_SUBTLE,
    TEXT_PRIMARY, TEXT_SECONDARY, WHITE,
};
use crate::ui::Ui;

/// One of the five glass materials, or Solid.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Clear,
    Frosted,
    Liquid,
    Satin,
    Smoked,
    /// No glass: the surface's own colour.
    Solid,
}

impl Kind {
    pub const ALL: [Kind; 6] = [
        Kind::Clear,
        Kind::Frosted,
        Kind::Liquid,
        Kind::Satin,
        Kind::Smoked,
        Kind::Solid,
    ];

    /// The material's parameters (`02` §3); Solid has none.
    pub fn recipe(self) -> Option<&'static Recipe> {
        match self {
            Kind::Clear => Some(&CLEAR),
            Kind::Frosted => Some(&FROSTED),
            Kind::Liquid => Some(&LIQUID),
            Kind::Satin => Some(&SATIN),
            Kind::Smoked => Some(&SMOKED),
            Kind::Solid => None,
        }
    }
}

/// Values the user chose in place of a material's own (`02` §3). The one
/// the material names as the user's to move stays in its range; the others
/// stay in their domain: blur up to the largest any material allows,
/// strengths 0–1, saturation 0–2.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Overrides {
    /// DIP.
    pub blur: Option<f32>,
    /// The tint's opacity, 0–1.
    pub tint_strength: Option<f32>,
    /// The tint's colour (its alpha is ignored).
    pub tint_colour: Option<Color>,
    /// 1 leaves the colours as they are.
    pub saturation: Option<f32>,
    /// The opacity of the edge's strongest stroke; the others follow.
    pub edge: Option<f32>,
    /// Another material's edge in place of its own.
    pub edge_of: Option<Edge>,
    /// Another light on it than its own.
    pub highlight: Option<Highlight>,
    /// How much of it there is with no backdrop, 0–1, in place of
    /// `FALLBACK_OPACITY`: for what has nothing to be read on it.
    pub solid: Option<f32>,
    /// 0–1.
    pub noise: Option<f32>,
}

/// A material and the user's changes to it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Material {
    pub kind: Kind,
    pub overrides: Overrides,
}

/// What a plate of a glass material is drawn with, in one theme.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Params {
    /// DIP.
    pub blur: f32,
    pub tint: Color,
    pub saturation: f32,
    pub edge: Edge,
    pub highlight: Highlight,
    pub noise: f32,
}

/// The largest blur the user may give any material.
fn blur_max() -> f32 {
    Kind::ALL
        .iter()
        .filter_map(|k| k.recipe())
        .map(|r| match r.knob {
            Knob::Blur(_, high) => high,
            Knob::Tint(..) => r.blur,
        })
        .fold(0.0, f32::max)
}

impl Material {
    pub const fn new(kind: Kind) -> Self {
        Self {
            kind,
            overrides: Overrides {
                blur: None,
                tint_strength: None,
                tint_colour: None,
                saturation: None,
                edge: None,
                edge_of: None,
                highlight: None,
                solid: None,
                noise: None,
            },
        }
    }

    /// Its parameters in `theme`, the user's changes applied; none for
    /// Solid.
    pub fn params(&self, theme: Theme) -> Option<Params> {
        let r = self.kind.recipe()?;
        let o = &self.overrides;
        let (blur_range, tint_range) = match r.knob {
            Knob::Blur(low, high) => ((low, high), (0.0, 1.0)),
            Knob::Tint(low, high) => ((0.0, blur_max()), (low, high)),
        };
        let base = r.tint.get(theme);
        let colour = o.tint_colour.unwrap_or(base);
        let strength = o.tint_strength.unwrap_or(base.a);
        Some(Params {
            blur: o.blur.unwrap_or(r.blur).clamp(blur_range.0, blur_range.1),
            tint: colour.with_alpha(strength.clamp(tint_range.0, tint_range.1)),
            saturation: o.saturation.unwrap_or(r.saturation).clamp(0.0, 2.0),
            edge: {
                let edge = o.edge_of.unwrap_or(r.edge);
                o.edge.map_or(edge, |e| edge_at(edge, e.clamp(0.0, 1.0)))
            },
            highlight: o.highlight.unwrap_or(r.highlight),
            noise: o.noise.unwrap_or(r.noise).clamp(0.0, 1.0),
        })
    }

    /// What a plate shows with no backdrop: the tint at 92 %, or as solid
    /// as [`Overrides::solid`] says. A tint that
    /// is light in the dark theme (Clear's and Liquid's white) is taken as
    /// it shows over the window's background, so the dark theme's light
    /// text stays readable on it. Solid shows `bg.overlay`.
    pub fn fallback(&self, theme: Theme) -> Color {
        match self.params(theme) {
            None => BG_OVERLAY.get(theme),
            Some(p) => {
                let tint = if theme == Theme::Dark && luminance(p.tint) > 0.5 {
                    over(p.tint, BG_BASE.dark)
                } else {
                    p.tint
                };
                let opacity = self.overrides.solid.unwrap_or(FALLBACK_OPACITY);
                tint.with_alpha(opacity.clamp(0.0, 1.0))
            }
        }
    }
}

/// How strong `bg.base` lies over `material` for text straight on it to be
/// read whatever is behind the window (`02` §11: at least 4.5:1, for
/// `text.primary` and `text.secondary`): the least that does, for the glass
/// of a whole window, which may be over anything.
pub fn veil(material: &Material, theme: Theme) -> f32 {
    let Some(p) = material.params(theme) else {
        return 0.0;
    };
    let base = BG_BASE.get(theme);
    // Between black and white behind it, every other backdrop.
    let read = |strength: f32| {
        [BLACK, WHITE].into_iter().all(|behind| {
            let seen = over(base.with_alpha(strength), over(p.tint, behind));
            [TEXT_PRIMARY, TEXT_SECONDARY]
                .iter()
                .all(|t| contrast(t.get(theme), seen) >= 4.5)
        })
    };
    (0..=100)
        .map(|n| n as f32 / 100.0)
        .find(|&s| read(s))
        .unwrap_or(1.0)
}

/// `edge` with its strongest stroke at `alpha`, the others in proportion.
fn edge_at(edge: Edge, alpha: f32) -> Edge {
    let times = |c: Color, k: f32| c.with_alpha((c.a * k).clamp(0.0, 1.0));
    match edge {
        Edge::Even(c) => Edge::Even(c.with_alpha(alpha)),
        Edge::Gradient { top, bottom } => {
            let k = if top.a > 0.0 { alpha / top.a } else { 0.0 };
            Edge::Gradient {
                top: times(top, k),
                bottom: times(bottom, k),
            }
        }
        Edge::Double { outer, inner } => {
            let k = if outer.a > 0.0 { alpha / outer.a } else { 0.0 };
            Edge::Double {
                outer: times(outer, k),
                inner: times(inner, k),
            }
        }
    }
}

/// Relative luminance (sRGB weights), ignoring alpha.
fn luminance(c: Color) -> f32 {
    0.2126 * c.r + 0.7152 * c.g + 0.0722 * c.b
}

/// `top` over the opaque `bottom`.
fn over(top: Color, bottom: Color) -> Color {
    let mix = |t: f32, b: f32| t * top.a + b * (1.0 - top.a);
    Color {
        r: mix(top.r, bottom.r),
        g: mix(top.g, bottom.g),
        b: mix(top.b, bottom.b),
        a: 1.0,
    }
}

/// Where glass takes what is behind it from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Backdrop {
    /// The window's own content under the plate.
    Window,
    /// What is behind the window: for top-level glass windows, which call
    /// [`crate::Window::use_host_backdrop`].
    Host,
}

/// How glass can be drawn now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    /// With what is behind it.
    Glass,
    /// No backdrop: transparency effects off, energy saver on, a remote
    /// session, or no graphics card that draws the screen (what is behind
    /// a window is black then). Each glass shows its tint at 92 %.
    Fallback,
    /// Windows' high contrast: the system's colours, no glass, no shadow
    /// (`02` §11).
    HighContrast,
}

/// What Windows says that glass depends on.
#[derive(Clone, Copy)]
struct Says {
    high_contrast: bool,
    transparency: bool,
    saver: bool,
    remote: bool,
    /// Its effects are drawn by a graphics card, not by the processor.
    fast: bool,
}

fn state_for(says: Says) -> State {
    if says.high_contrast {
        State::HighContrast
    } else if !says.transparency || says.saver || says.remote || !says.fast {
        State::Fallback
    } else {
        State::Glass
    }
}

/// What Windows allows now, on a thread with a compositor. Without
/// `settings` or `capabilities` they are asked for.
pub fn windows_state(
    settings: Option<&UISettings>,
    capabilities: Option<&CompositionCapabilities>,
) -> State {
    let transparency = match settings {
        Some(s) => s.AdvancedEffectsEnabled(),
        None => UISettings::new().and_then(|s| s.AdvancedEffectsEnabled()),
    };
    let fast = match capabilities {
        Some(c) => c.AreEffectsFast(),
        None => CompositionCapabilities::GetForCurrentView().and_then(|c| c.AreEffectsFast()),
    };
    state_for(Says {
        high_contrast: high_contrast(),
        transparency: transparency.unwrap_or(true),
        saver: PowerManager::EnergySaverStatus().is_ok_and(|s| s == EnergySaverStatus::On),
        // SAFETY: a plain metric query.
        remote: unsafe { GetSystemMetrics(SM_REMOTESESSION) } != 0,
        fast: fast.unwrap_or(true),
    })
}

/// Windows' colours of now, as its contrast theme set them.
fn system_colours() -> System {
    System {
        window: system(COLOR_WINDOW),
        text: system(COLOR_WINDOWTEXT),
        faint: system(COLOR_GRAYTEXT),
        chosen: system(COLOR_HIGHLIGHT),
    }
}

/// The tokens of this thread as Windows has it now: its own colours while a
/// contrast theme is on.
pub(crate) fn read_contrast() -> bool {
    set_system(high_contrast().then(system_colours))
}

/// While Windows' high contrast is on, the theme its window colour is nearer
/// to: light or dark is the contrast theme's to say, not the mode Windows or
/// the user chose (Windows leaves that as it was, or sets it to light under
/// a dark contrast theme).
pub fn contrast_theme() -> Option<Theme> {
    high_contrast().then(|| system_colours().theme())
}

fn high_contrast() -> bool {
    let mut hc = HIGHCONTRASTW {
        cbSize: size_of::<HIGHCONTRASTW>() as u32,
        ..Default::default()
    };
    // SAFETY: `hc` is a HIGHCONTRASTW with its size set.
    let read = unsafe {
        SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            hc.cbSize,
            Some((&raw mut hc).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    read.is_ok() && hc.dwFlags.contains(HCF_HIGHCONTRASTON)
}

/// A system colour (`GetSysColor`), opaque: in high contrast, what is
/// drawn on a plate takes `COLOR_WINDOWTEXT` (the plate is `COLOR_WINDOW`).
pub fn system(index: windows::Win32::Graphics::Gdi::SYS_COLOR_INDEX) -> Color {
    // SAFETY: a plain query.
    let v = unsafe { GetSysColor(index) };
    let byte = |shift: u32| ((v >> shift) & 0xFF) as f32 / 255.0;
    Color {
        r: byte(0),
        g: byte(8),
        b: byte(16),
        a: 1.0,
    }
}

/// A cache key: a tag and the bits of some numbers.
type Key = Vec<u32>;

fn key(tag: u32, values: &[f32]) -> Key {
    std::iter::once(tag)
        .chain(values.iter().map(|v| v.to_bits()))
        .collect()
}

fn colour_bits(c: Color) -> [f32; 4] {
    [c.r, c.g, c.b, c.a]
}

/// The glass of one UI thread: the shared brushes and drawings, the live
/// plates and whether glass can be drawn ([`Ui::glass`]).
pub struct Glass {
    compositor: Compositor,
    d2d: ID2D1Factory,
    brushes: RefCell<HashMap<Key, CompositionEffectBrush>>,
    factories: RefCell<HashMap<Key, CompositionEffectFactory>>,
    made: Cell<u64>,
    nines: RefCell<HashMap<Key, (Surface, CompositionNineGridBrush)>>,
    noise: RefCell<HashMap<Key, Surface>>,
    cuts: RefCell<HashMap<Key, CompositionEffectBrush>>,
    plates: RefCell<Vec<Weak<PlateInner>>>,
    /// The keys of what the plate being drawn took of all these.
    taken: RefCell<Vec<Key>>,
    /// How many of them stayed when they were last gone through
    /// ([`Glass::sweep`]).
    kept: Cell<usize>,
    windows: Cell<State>,
    forced: Cell<Option<State>>,
    watchers: RefCell<Vec<Rc<Watcher>>>,
    settings: Option<UISettings>,
    capabilities: Option<CompositionCapabilities>,
    tokens: [Option<i64>; 3],
}

/// Somebody told of a change of how glass is drawn, until it is gone.
struct Watcher {
    gone: Box<dyn Fn() -> bool>,
    tell: Box<dyn Fn()>,
}

impl Glass {
    pub(crate) fn new(ui: &Ui) -> Result<Self> {
        // SAFETY: no pointers but the returned factory.
        let d2d: ID2D1Factory =
            unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)? };
        // Windows raises the events on its own threads: the UI thread
        // reads the state again.
        let again = |poster: crate::Poster| {
            move || {
                poster.post(|| {
                    if let Some(ui) = Ui::current() {
                        if let Some(glass) = ui.glass_made() {
                            glass.refresh(&ui);
                        }
                    }
                });
            }
        };
        let settings = UISettings::new().ok();
        let effects_token = match &settings {
            Some(s) => {
                let f = again(ui.poster()?);
                s.AdvancedEffectsEnabledChanged(&TypedEventHandler::new(move |_, _| {
                    f();
                    Ok(())
                }))
                .ok()
            }
            None => None,
        };
        let f = again(ui.poster()?);
        let saver_token = PowerManager::EnergySaverStatusChanged(
            &EventHandler::<IInspectable>::new(move |_, _| {
                f();
                Ok(())
            }),
        )
        .ok();
        // They change with the graphics driver (one that is put in anew,
        // Windows' basic one meanwhile).
        let capabilities = CompositionCapabilities::GetForCurrentView().ok();
        let capabilities_token = match &capabilities {
            Some(c) => {
                let f = again(ui.poster()?);
                c.Changed(&TypedEventHandler::new(move |_, _| {
                    f();
                    Ok(())
                }))
                .ok()
            }
            None => None,
        };
        Ok(Self {
            compositor: ui.compositor().clone(),
            d2d,
            brushes: RefCell::default(),
            factories: RefCell::default(),
            made: Cell::new(0),
            nines: RefCell::default(),
            noise: RefCell::default(),
            cuts: RefCell::default(),
            plates: RefCell::default(),
            taken: RefCell::default(),
            kept: Cell::new(0),
            windows: Cell::new(windows_state(settings.as_ref(), capabilities.as_ref())),
            forced: Cell::new(None),
            watchers: RefCell::new(Vec::new()),
            settings,
            capabilities,
            tokens: [effects_token, saver_token, capabilities_token],
        })
    }

    /// How glass is drawn now.
    pub fn state(&self) -> State {
        self.forced.get().unwrap_or(self.windows.get())
    }

    /// Glass drawn as `state` whatever Windows says; `None` follows Windows
    /// again.
    pub fn force(&self, ui: &Ui, state: Option<State>) {
        let before = self.state();
        self.forced.set(state);
        let coloured = self.colour_tokens();
        self.apply_all(ui);
        if self.state() != before || coloured {
            self.changed();
        }
    }

    /// The tokens take the system's colours in high contrast, as they are
    /// now, and their own otherwise. Whether that is a change.
    fn colour_tokens(&self) -> bool {
        set_system((self.state() == State::HighContrast).then(system_colours))
    }

    /// Reads Windows' state again, and in high contrast its colours (it
    /// says that a contrast theme is on before the colours are there, and
    /// one may follow another); plates follow a change.
    pub fn refresh(&self, ui: &Ui) {
        let before = self.state();
        let now = windows_state(self.settings.as_ref(), self.capabilities.as_ref());
        let new = now != self.windows.replace(now);
        let coloured = self.colour_tokens();
        if new || coloured {
            self.apply_all(ui);
        }
        if self.state() != before || coloured {
            self.changed();
        }
    }

    /// Calls `f` after the state, or the colours of high contrast, change,
    /// once the plates follow it.
    pub fn watch(&self, f: impl Fn() + 'static) {
        self.hear(Watcher {
            gone: Box::new(|| false),
            tell: Box::new(f),
        });
    }

    /// The same while `of` is there: with it goes what is kept to tell it.
    pub fn watch_for<T: 'static>(&self, of: &Rc<T>, f: impl Fn(&Rc<T>) + 'static) {
        let (lives, told) = (Rc::downgrade(of), Rc::downgrade(of));
        self.hear(Watcher {
            gone: Box::new(move || lives.strong_count() == 0),
            tell: Box::new(move || {
                if let Some(of) = told.upgrade() {
                    f(&of);
                }
            }),
        });
    }

    fn hear(&self, watcher: Watcher) {
        let mut watchers = self.watchers.borrow_mut();
        watchers.retain(|w| !(w.gone)());
        watchers.push(Rc::new(watcher));
    }

    fn changed(&self) {
        let watchers = self.watchers.borrow().clone();
        for w in watchers {
            (w.tell)();
        }
    }

    /// Gives every brush that shows what is behind its window a new host
    /// backdrop (a new DWM forgot the old one's window).
    pub fn renew_host(&self, ui: &Ui) {
        let host = Backdrop::Host as u32;
        let renewed = self.brushes.borrow().iter().try_for_each(|(id, brush)| {
            if id.last() == Some(&host) {
                brush.SetSourceParameter(
                    &HSTRING::from("Backdrop"),
                    &self.backdrop(Backdrop::Host)?,
                )?;
            }
            Ok::<(), windows::core::Error>(())
        });
        if let Err(e) = renewed {
            ui.report(&e);
        }
        self.apply_all(ui);
    }

    /// Effect brushes made so far: one per material, parameters, backdrop
    /// and scale, shared by the plates.
    pub fn brushes_made(&self) -> u64 {
        self.made.get()
    }

    /// Brushes, their factories and drawings kept for the plates now.
    pub fn held(&self) -> usize {
        self.brushes.borrow().len()
            + self.factories.borrow().len()
            + self.nines.borrow().len()
            + self.noise.borrow().len()
            + self.cuts.borrow().len()
    }

    /// Plates, and those told of a change of how glass is drawn, that are
    /// kept in mind now: not many more than there are.
    pub fn listed(&self) -> (usize, usize) {
        (self.plates.borrow().len(), self.watchers.borrow().len())
    }

    /// The plate being drawn is drawn with what is kept under `id`.
    fn take(&self, id: Key) {
        self.taken.borrow_mut().push(id);
    }

    /// Lets go of what no plate is drawn with any more: a slider drawn
    /// along its range makes a brush and four drawings at each step. Only
    /// once there is twice what stayed the last time, and some more: what
    /// comes back soon (a menu's plate) is not made again each time.
    fn sweep(&self) {
        if self.held() > 2 * self.kept.get() + SPARE {
            self.forget();
        }
    }

    /// Lets go of all of it that no plate is drawn with now: a plate that
    /// went leaves a drawing for each radius it had, and each is 130 KB on
    /// WARP ([`crate::surface::Surfaces::live`]).
    pub fn forget(&self) {
        let mut used: HashSet<Key> = HashSet::new();
        for plate in self.plates.borrow().iter().filter_map(Weak::upgrade) {
            used.extend(plate.uses.borrow().iter().cloned());
        }
        self.brushes.borrow_mut().retain(|id, _| used.contains(id));
        // One of a single number is the same for every plate.
        self.factories
            .borrow_mut()
            .retain(|id, _| id.len() == 1 || used.contains(id));
        self.nines.borrow_mut().retain(|id, _| used.contains(id));
        self.noise.borrow_mut().retain(|id, _| used.contains(id));
        self.cuts.borrow_mut().retain(|id, _| used.contains(id));
        self.kept.set(self.held());
    }

    fn apply_all(&self, ui: &Ui) {
        let live: Vec<Rc<PlateInner>> = {
            let mut plates = self.plates.borrow_mut();
            plates.retain(|p| p.strong_count() > 0);
            plates.iter().filter_map(Weak::upgrade).collect()
        };
        for plate in live {
            if let Err(e) = Plate(plate).apply(ui) {
                ui.report(&e);
            }
        }
    }

    /// An effect factory for `graph`, made once per `id`.
    /// No property of a factory is made animatable: the desktop compositor
    /// fails on some (an animatable transform matrix over a backdrop).
    fn factory(
        &self,
        id: &Key,
        graph: impl FnOnce() -> Result<effects::Graph>,
    ) -> Result<CompositionEffectFactory> {
        if let Some(f) = self.factories.borrow().get(id) {
            return Ok(f.clone());
        }
        let f = self.compositor.CreateEffectFactory(&graph()?)?;
        self.factories.borrow_mut().insert(id.clone(), f.clone());
        Ok(f)
    }

    fn backdrop(&self, backdrop: Backdrop) -> Result<CompositionBrush> {
        Ok(match backdrop {
            Backdrop::Window => self.compositor.CreateBackdropBrush()?.cast()?,
            Backdrop::Host => self.compositor.CreateHostBackdropBrush()?.cast()?,
        })
    }

    /// The shared brush of a glass material.
    fn material(
        &self,
        ui: &Ui,
        p: &Params,
        backdrop: Backdrop,
        scale: f32,
    ) -> Result<CompositionEffectBrush> {
        let id = brush_key(0, p, backdrop, scale);
        let made_by = brush_key(1, p, backdrop, 1.0);
        self.take(id.clone());
        self.take(made_by.clone());
        if p.noise > 0.0 {
            self.take(key(0, &[scale]));
        }
        if let Some(b) = self.brushes.borrow().get(&id) {
            return Ok(b.clone());
        }
        let factory = self.factory(&made_by, || graph(p, haze(p, backdrop)))?;
        let brush = factory.CreateBrush()?;
        brush.SetSourceParameter(&HSTRING::from("Backdrop"), &self.backdrop(backdrop)?)?;
        if p.noise > 0.0 {
            brush.SetSourceParameter(&HSTRING::from("Noise"), &self.noise(ui, scale)?)?;
        }
        self.made.set(self.made.get() + 1);
        self.brushes.borrow_mut().insert(id, brush.clone());
        Ok(brush)
    }

    /// The shared brush of Liquid's rim: what is behind it (the glass),
    /// brighter.
    fn rim(&self, backdrop: Backdrop) -> Result<CompositionEffectBrush> {
        let id = vec![8, backdrop as u32];
        self.take(id.clone());
        if let Some(b) = self.brushes.borrow().get(&id) {
            return Ok(b.clone());
        }
        let factory = self.factory(&key(9, &[]), || {
            effects::exposure(
                "Light",
                effects::source("Backdrop")?,
                (1.0 + LENS_LIGHT).log2(),
            )?
            .cast()
        })?;
        let brush = factory.CreateBrush()?;
        brush.SetSourceParameter(&HSTRING::from("Backdrop"), &self.backdrop(backdrop)?)?;
        self.made.set(self.made.get() + 1);
        self.brushes.borrow_mut().insert(id, brush.clone());
        Ok(brush)
    }

    /// The grain: one tile of noise, a texel a physical pixel, repeated by
    /// the graph.
    fn noise(&self, ui: &Ui, scale: f32) -> Result<CompositionBrush> {
        let id = key(0, &[scale]);
        if let Some(s) = self.noise.borrow().get(&id) {
            return s.brush().clone().cast();
        }
        let side = NOISE_TEXELS as f32 / scale;
        let surface = ui.surfaces().create(
            Size {
                Width: side,
                Height: side,
            },
            scale,
            Box::new(paint_noise),
        )?;
        let brush = surface.brush();
        brush.SetStretch(CompositionStretch::None)?;
        brush.SetHorizontalAlignmentRatio(0.0)?;
        brush.SetVerticalAlignmentRatio(0.0)?;
        brush.SetScale(Vector2 {
            X: 1.0 / scale,
            Y: 1.0 / scale,
        })?;
        let out = brush.clone().cast()?;
        self.noise.borrow_mut().insert(id, surface);
        Ok(out)
    }

    /// A nine-grid drawing, made once per `id`: a square of whole pixels,
    /// `corner` rounded up to them at each side and two DIPs between,
    /// painted by `paint` all over (its far edges on a pixel, as its near
    /// ones), its corners kept.
    fn nine(
        &self,
        ui: &Ui,
        id: Key,
        corner: f32,
        scale: f32,
        paint: impl Fn(&ID2D1DeviceContext, f32) -> Result<()> + 'static,
    ) -> Result<CompositionNineGridBrush> {
        self.take(id.clone());
        if let Some((_, b)) = self.nines.borrow().get(&id) {
            return Ok(b.clone());
        }
        // Two physical pixels at least: the edge's strokes (two for a
        // double edge) stay in the border with square corners too, not
        // stretched across the middle.
        let inset = (corner * scale).ceil().max(2.0);
        let side = (2.0 * inset + (2.0 * scale).ceil()) / scale;
        let surface = ui.surfaces().create(
            Size {
                Width: side,
                Height: side,
            },
            scale,
            Box::new(move |dc, size| paint(dc, size.Width)),
        )?;
        surface.brush().SetStretch(CompositionStretch::Fill)?;
        let brush = self.compositor.CreateNineGridBrush()?;
        brush.SetSource(surface.brush())?;
        brush.SetInsets(inset)?;
        brush.SetInsetScales(1.0 / scale)?;
        self.nines.borrow_mut().insert(id, (surface, brush.clone()));
        Ok(brush)
    }

    /// The plate's shape, filled: what casts its shadows.
    fn shape(&self, ui: &Ui, radius: f32, scale: f32) -> Result<CompositionNineGridBrush> {
        self.nine(
            ui,
            key(1, &[radius, scale]),
            radius,
            scale,
            move |dc, side| fill_rounded(dc, rect(0.0, 0.0, side, side), radius, MASK),
        )
    }

    /// The shadow layer's cut: the layer's content where the plate is not.
    fn cut(&self, ui: &Ui, radius: f32, scale: f32) -> Result<CompositionEffectBrush> {
        let id = key(0, &[radius, scale]);
        self.take(id.clone());
        // Its hole is painted again with it when the graphics card is lost.
        let hole_id = key(2, &[radius, scale]);
        self.take(hole_id.clone());
        if let Some(b) = self.cuts.borrow().get(&id) {
            return Ok(b.clone());
        }
        let factory = self.factory(&key(3, &[]), || {
            effects::composite(
                "Cut",
                Mode::DestinationOut,
                vec![effects::source("Layer")?, effects::source("Hole")?],
            )?
            .cast()
        })?;
        let m = SHADOW_MARGIN;
        let hole = self.nine(ui, hole_id, m + radius, scale, move |dc, side| {
            fill_rounded(dc, rect(m, m, side - 2.0 * m, side - 2.0 * m), radius, MASK)
        })?;
        // An effect lays its sources out in the layer's physical pixels,
        // not in DIPs: the hole's corners keep their pixels, or above
        // 100 % the hole outgrows the plate and cuts its shadow away.
        hole.SetInsetScales(1.0)?;
        let brush = factory.CreateBrush()?;
        brush.SetSourceParameter(&HSTRING::from("Hole"), &hole)?;
        self.cuts.borrow_mut().insert(id, brush.clone());
        Ok(brush)
    }

    /// The edge: its strokes, one physical pixel each.
    fn stroke(&self, ui: &Ui, edge: Edge, radius: f32, scale: f32) -> Result<CompositionBrush> {
        if let Edge::Gradient { top, bottom } = edge {
            // The stroke's shape as a mask under a gradient brush.
            let mask = self.stroke(ui, Edge::Even(MASK), radius, scale)?;
            let gradient = self.compositor.CreateLinearGradientBrush()?;
            gradient.SetStartPoint(Vector2 { X: 0.0, Y: 0.0 })?;
            gradient.SetEndPoint(Vector2 { X: 0.0, Y: 1.0 })?;
            let stops = gradient.ColorStops()?;
            stops.Append(
                &self
                    .compositor
                    .CreateColorGradientStopWithOffsetAndColor(0.0, ui_color(top))?,
            )?;
            stops.Append(
                &self
                    .compositor
                    .CreateColorGradientStopWithOffsetAndColor(1.0, ui_color(bottom))?,
            )?;
            let masked = self.compositor.CreateMaskBrush()?;
            masked.SetSource(&gradient)?;
            masked.SetMask(&mask)?;
            return masked.cast();
        }
        let (outer, inner) = match edge {
            Edge::Even(c) => (c, None),
            Edge::Double { outer, inner } => (outer, Some(inner)),
            Edge::Gradient { .. } => unreachable!("handled above"),
        };
        let mut id = key(4, &[radius, scale]);
        id.extend(colour_bits(outer).map(f32::to_bits));
        id.extend(inner.map_or([0.0; 4], colour_bits).map(f32::to_bits));
        let brush = self.nine(ui, id, radius, scale, move |dc, side| {
            let px = pixel(dc);
            stroke_rounded(dc, side, radius, 0.5 * px, px, outer)?;
            if let Some(inner) = inner {
                stroke_rounded(dc, side, radius, 1.5 * px, px, inner)?;
            }
            Ok(())
        })?;
        brush.cast()
    }

    /// A curve `r` in radius from an edge into a plate's left or `right`
    /// side: a square without the quarter of a circle, and [`EAR_UNDER`]
    /// more of it under the plate.
    fn ear(&self, r: f32, right: bool) -> Result<CompositionPath> {
        let at = |x: f32, y: f32| Vector2 { X: x, Y: y };
        let (all, u) = (r + EAR_UNDER, EAR_UNDER);
        let (start, lines) = if right {
            (at(u, r), [at(0.0, r), at(0.0, 0.0), at(all, 0.0)])
        } else {
            (at(0.0, 0.0), [at(all, 0.0), at(all, r), at(r, r)])
        };
        // SAFETY: geometry made on this thread; the sink is closed before
        // the path is used.
        let path = unsafe {
            let path = self.d2d.CreatePathGeometry()?;
            let sink = path.Open()?;
            sink.BeginFigure(start, D2D1_FIGURE_BEGIN_FILLED);
            for to in lines {
                sink.AddLine(to);
            }
            sink.AddArc(&D2D1_ARC_SEGMENT {
                point: start,
                size: D2D_SIZE_F {
                    width: r,
                    height: r,
                },
                rotationAngle: 0.0,
                sweepDirection: D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE,
                arcSize: D2D1_ARC_SIZE_SMALL,
            });
            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
            sink.Close()?;
            path
        };
        composition_path(&path.cast()?)
    }

    /// The highlight, if the material has one to draw.
    fn highlight(
        &self,
        ui: &Ui,
        highlight: Highlight,
        radius: f32,
        scale: f32,
    ) -> Result<Option<CompositionBrush>> {
        let (tag, colour) = match highlight {
            // Both live in the corners: square ones have none.
            Highlight::Arc(_) | Highlight::Glow(_) if radius <= 0.0 => return Ok(None),
            Highlight::Arc(c) => (5, c),
            Highlight::Glow(c) => (6, c),
            Highlight::Line(c) => (7, c),
            Highlight::None | Highlight::Lens => return Ok(None),
        };
        let mut id = key(tag, &[radius, scale]);
        id.extend(colour_bits(colour).map(f32::to_bits));
        let brush = self.nine(ui, id, radius, scale, move |dc, side| match highlight {
            Highlight::Arc(c) => arc(dc, radius, c),
            Highlight::Glow(c) => glow(dc, side, radius, c),
            Highlight::Line(c) => top_line(dc, side, radius, c),
            Highlight::None | Highlight::Lens => Ok(()),
        })?;
        Ok(Some(brush.cast()?))
    }
}

impl Drop for Glass {
    fn drop(&mut self) {
        let [effects, saver, capabilities] = self.tokens;
        if let (Some(s), Some(t)) = (&self.settings, effects) {
            let _ = s.RemoveAdvancedEffectsEnabledChanged(t);
        }
        if let Some(t) = saver {
            let _ = PowerManager::RemoveEnergySaverStatusChanged(t);
        }
        if let (Some(c), Some(t)) = (&self.capabilities, capabilities) {
            let _ = c.RemoveChanged(t);
        }
    }
}

/// A cache key for a glass brush.
fn brush_key(tag: u32, p: &Params, backdrop: Backdrop, scale: f32) -> Key {
    let edge = match p.edge {
        Edge::Even(c) => [colour_bits(c), [0.0; 4]],
        Edge::Gradient { top, bottom } => [colour_bits(top), colour_bits(bottom)],
        Edge::Double { outer, inner } => [colour_bits(outer), colour_bits(inner)],
    };
    let mut id = key(tag, &[p.blur, p.saturation, p.noise, scale]);
    id.extend(colour_bits(p.tint).map(f32::to_bits));
    id.extend(edge.iter().flatten().map(|v| v.to_bits()));
    id.push(backdrop as u32);
    id
}

/// How much of a glass is the picture Windows hands over of what is behind
/// the window, 0-1. It comes blurred already, far more than Clear is: a
/// glass of no blur is laid on what shows through the window itself, and
/// one of as much as Clear can have, or more, on the picture alone.
pub fn haze(p: &Params, backdrop: Backdrop) -> f32 {
    let Knob::Blur(low, high) = CLEAR.knob else {
        return 1.0;
    };
    match backdrop {
        Backdrop::Window => 1.0,
        Backdrop::Host => ((p.blur - low) / (high - low)).clamp(0.0, 1.0),
    }
}

/// The material's effect graph: the backdrop blurred, its saturation
/// changed, as much of it as `haze` says, the tint over it, the grain over
/// that.
fn graph(p: &Params, haze: f32) -> Result<effects::Graph> {
    let mut e = effects::source("Backdrop")?;
    if p.blur > 0.0 {
        e = effects::blur("Blur", e, p.blur)?;
    }
    if p.saturation != 1.0 {
        e = effects::saturation("Saturation", e, p.saturation)?;
    }
    if haze < 1.0 {
        e = effects::opacity("Haze", e, haze)?;
    }
    let mut layers = vec![e, effects::colour("Tint", p.tint)?];
    if p.noise > 0.0 {
        let grain = effects::tiled("Tile", effects::source("Noise")?)?;
        layers.push(effects::opacity("Grain", grain, p.noise)?);
    }
    effects::composite("Glass", Mode::SourceOver, layers)?.cast()
}

/// How much more than twice what stayed is kept before [`Glass::sweep`]
/// goes through it.
const SPARE: usize = 32;

/// How far a hanging plate's curves reach under it, DIPs: where its side is
/// not on a whole pixel, both are half there and the ground would show as a
/// line between them.
const EAR_UNDER: f32 = 0.75;

/// The noise tile's side, in texels.
const NOISE_TEXELS: u32 = 128;

/// Room around a plate for its shadows: the ambient layer's blur and drop.
const SHADOW_MARGIN: f32 = 2.0 * (AMBIENT.blur + AMBIENT.y);

/// Drawn where only the alpha counts (masks).
const MASK: Color = BG_BASE.dark;

/// One physical pixel, in DIPs.
fn pixel(dc: &ID2D1DeviceContext) -> f32 {
    let (mut x, mut y) = (96.0, 96.0);
    // SAFETY: reads the context's DPI into the two values.
    unsafe { dc.GetDpi(&mut x, &mut y) };
    96.0 / x
}

fn rect(x: f32, y: f32, w: f32, h: f32) -> D2D_RECT_F {
    D2D_RECT_F {
        left: x,
        top: y,
        right: x + w,
        bottom: y + h,
    }
}

fn fill_rounded(dc: &ID2D1DeviceContext, r: D2D_RECT_F, radius: f32, c: Color) -> Result<()> {
    // SAFETY: drawing calls on a context between BeginDraw and EndDraw.
    unsafe {
        let brush = dc.CreateSolidColorBrush(&d2d(c), None)?;
        dc.FillRoundedRectangle(
            &D2D1_ROUNDED_RECT {
                rect: r,
                radiusX: radius,
                radiusY: radius,
            },
            &brush,
        );
    }
    Ok(())
}

/// A stroke `width` wide whose middle runs `inset` inside the border of a
/// square of `side` with corners `radius`.
fn stroke_rounded(
    dc: &ID2D1DeviceContext,
    side: f32,
    radius: f32,
    inset: f32,
    width: f32,
    c: Color,
) -> Result<()> {
    // SAFETY: drawing calls on a context between BeginDraw and EndDraw.
    unsafe {
        let brush = dc.CreateSolidColorBrush(&d2d(c), None)?;
        dc.DrawRoundedRectangle(
            &D2D1_ROUNDED_RECT {
                rect: rect(inset, inset, side - 2.0 * inset, side - 2.0 * inset),
                radiusX: (radius - inset).max(0.0),
                radiusY: (radius - inset).max(0.0),
            },
            &brush,
            width,
            None,
        );
    }
    Ok(())
}

fn gradient(
    dc: &ID2D1DeviceContext,
    from: Vector2,
    to: Vector2,
    stops: &[(f32, Color)],
) -> Result<ID2D1LinearGradientBrush> {
    let stops: Vec<D2D1_GRADIENT_STOP> = stops
        .iter()
        .map(|&(position, c)| D2D1_GRADIENT_STOP {
            position,
            color: d2d(c),
        })
        .collect();
    let rt: &ID2D1RenderTarget = dc;
    // SAFETY: drawing resources of a context between BeginDraw and EndDraw.
    unsafe {
        let collection =
            rt.CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)?;
        rt.CreateLinearGradientBrush(
            &D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                startPoint: from,
                endPoint: to,
            },
            None,
            &collection,
        )
    }
}

fn point(x: f32, y: f32) -> Vector2 {
    Vector2 { X: x, Y: y }
}

/// Clear's specular arc: along the top-left corner, brightest at its
/// middle.
fn arc(dc: &ID2D1DeviceContext, radius: f32, c: Color) -> Result<()> {
    let px = pixel(dc);
    let r = (radius - 0.5 * px).max(0.0);
    let (start, end) = (point(0.5 * px, radius), point(radius, 0.5 * px));
    let brush = gradient(
        dc,
        start,
        end,
        &[(0.0, c.with_alpha(0.0)), (0.5, c), (1.0, c.with_alpha(0.0))],
    )?;
    // SAFETY: drawing calls on a context between BeginDraw and EndDraw; the
    // sink is closed before the geometry is drawn.
    unsafe {
        let path = dc.GetFactory()?.CreatePathGeometry()?;
        let sink = path.Open()?;
        sink.BeginFigure(start, D2D1_FIGURE_BEGIN_HOLLOW);
        sink.AddArc(&D2D1_ARC_SEGMENT {
            point: end,
            size: D2D_SIZE_F {
                width: r,
                height: r,
            },
            rotationAngle: 0.0,
            sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
            arcSize: D2D1_ARC_SIZE_SMALL,
        });
        sink.EndFigure(D2D1_FIGURE_END_OPEN);
        sink.Close()?;
        dc.DrawGeometry(&path, &brush, px, None);
    }
    Ok(())
}

/// Frosted's glow: from `c` at the top to nothing a corner radius down.
fn glow(dc: &ID2D1DeviceContext, side: f32, radius: f32, c: Color) -> Result<()> {
    let brush = gradient(
        dc,
        point(0.0, 0.0),
        point(0.0, radius),
        &[(0.0, c), (1.0, c.with_alpha(0.0))],
    )?;
    // SAFETY: drawing calls on a context between BeginDraw and EndDraw.
    unsafe {
        dc.FillRoundedRectangle(
            &D2D1_ROUNDED_RECT {
                rect: rect(0.0, 0.0, side, side),
                radiusX: radius,
                radiusY: radius,
            },
            &brush,
        );
    }
    Ok(())
}

/// Smoked's line: one pixel just inside the top edge, between the
/// corners.
fn top_line(dc: &ID2D1DeviceContext, side: f32, radius: f32, c: Color) -> Result<()> {
    let px = pixel(dc);
    // SAFETY: drawing calls on a context between BeginDraw and EndDraw.
    unsafe {
        let brush = dc.CreateSolidColorBrush(&d2d(c), None)?;
        dc.FillRectangle(&rect(radius, px, side - 2.0 * radius, px), &brush);
    }
    Ok(())
}

/// Grey noise, the same every time (a fixed xorshift seed), opaque.
fn paint_noise(dc: &ID2D1DeviceContext, size: Size) -> Result<()> {
    let n = NOISE_TEXELS;
    let mut seed: u32 = 0x9E37_79B9;
    let mut texels = Vec::with_capacity((n * n * 4) as usize);
    for _ in 0..n * n {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        let v = (seed >> 24) as u8;
        texels.extend_from_slice(&[v, v, v, 255]);
    }
    let (mut dpi, mut _y) = (96.0, 96.0);
    let rt: &ID2D1RenderTarget = dc;
    // SAFETY: the bitmap is made from `texels`, which outlives the call,
    // and drawn on a context between BeginDraw and EndDraw.
    unsafe {
        dc.GetDpi(&mut dpi, &mut _y);
        let bitmap = rt.CreateBitmap(
            D2D_SIZE_U {
                width: n,
                height: n,
            },
            Some(texels.as_ptr().cast()),
            n * 4,
            &D2D1_BITMAP_PROPERTIES {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: dpi,
                dpiY: dpi,
            },
        )?;
        rt.DrawBitmap(
            &bitmap,
            Some(&rect(0.0, 0.0, size.Width, size.Height)),
            1.0,
            D2D1_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR,
            None,
        );
    }
    Ok(())
}

/// A Direct2D geometry handed to composition (a clip's path).
#[implement(IGeometrySource2D, IGeometrySource2DInterop)]
struct Geometry(ID2D1Geometry);

/// `geometry` (DIPs) as a composition path: a shape drawn by the
/// compositor beside a plate, rasterised as the plate is (no seam
/// between a bitmap and the plate's edge).
pub fn composition_path(geometry: &ID2D1Geometry) -> Result<CompositionPath> {
    let source: IGeometrySource2D = Geometry(geometry.clone()).into();
    CompositionPath::Create(&source)
}

impl IGeometrySource2D_Impl for Geometry_Impl {}

impl IGeometrySource2DInterop_Impl for Geometry_Impl {
    fn GetGeometry(&self) -> Result<ID2D1Geometry> {
        Ok(self.0.clone())
    }

    fn TryGetGeometryUsingFactory(&self, _factory: Ref<ID2D1Factory>) -> Result<ID2D1Geometry> {
        Err(E_NOTIMPL.into())
    }
}

/// How a plate is set up.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Setup {
    material: Material,
    backdrop: Backdrop,
    radius: f32,
    theme: Theme,
    scale: f32,
    size: (f32, f32),
}

/// One surface of glass (see the module).
#[derive(Clone)]
pub struct Plate(Rc<PlateInner>);

pub(crate) struct PlateInner {
    holder: ContainerVisual,
    shadow: LayerVisual,
    casters: [SpriteVisual; 2],
    _body: ContainerVisual,
    outline: CompositionRoundedRectangleGeometry,
    glass: SpriteVisual,
    rim: SpriteVisual,
    band: CompositionPathGeometry,
    /// What lies behind the plate's content in place of the glass
    /// ([`Plate::backing`]).
    backing: ContainerVisual,
    /// Brushes over the glass ([`Plate::set_layers`]).
    layers: ContainerVisual,
    /// Whether the glass itself shows ([`Plate::show_glass`]).
    glass_shown: Cell<bool>,
    /// The size its visuals were last given ([`Plate::apply`]).
    sized: Cell<Option<(f32, f32)>>,
    /// Whether its shadows show ([`Plate::show_shadow`]), and whether
    /// high contrast took them away when it was last drawn.
    shadow_shown: Cell<bool>,
    contrast: Cell<bool>,
    /// Whether its edge shows ([`Plate::show_edge`]).
    edged: Cell<bool>,
    /// Whether its edge, highlight and rim show ([`Plate::show_frame`]).
    framed: Cell<bool>,
    edge: SpriteVisual,
    highlight: SpriteVisual,
    content: ContainerVisual,
    /// Its curves beside an edge it hangs from ([`Plate::set_ears`]).
    ears: RefCell<Vec<SpriteVisual>>,
    /// Its corners by its height ([`Plate::follow_radius`]).
    rounding: Cell<Option<[(f32, f32); 2]>>,
    setup: Cell<Setup>,
    /// The keys of what it was last drawn with, of what all plates share.
    uses: RefCell<Vec<Key>>,
}

impl Plate {
    /// A plate of `material` with corners `radius` (DIP), in `theme`, at
    /// `scale` (physical pixels per DIP). Size it with [`Plate::set_size`]
    /// and put it in a visual tree with [`Plate::visual`].
    pub fn new(
        ui: &Ui,
        material: Material,
        backdrop: Backdrop,
        radius: f32,
        theme: Theme,
        scale: f32,
    ) -> Result<Self> {
        let c = ui.compositor();
        let holder = c.CreateContainerVisual()?;
        let shadow = c.CreateLayerVisual()?;
        let casters = [c.CreateSpriteVisual()?, c.CreateSpriteVisual()?];
        for (caster, layer) in casters.iter().zip([AMBIENT, CONTACT]) {
            caster.SetShadow(&drop_shadow(c, layer)?)?;
            shadow.Children()?.InsertAtTop(caster)?;
        }
        let body = c.CreateContainerVisual()?;
        body.SetRelativeSizeAdjustment(Vector2 { X: 1.0, Y: 1.0 })?;
        let outline = c.CreateRoundedRectangleGeometry()?;
        body.SetClip(&c.CreateGeometricClipWithGeometry(&outline)?)?;
        let glass = c.CreateSpriteVisual()?;
        glass.SetRelativeSizeAdjustment(Vector2 { X: 1.0, Y: 1.0 })?;
        // Over the glass: its backdrop is the glass.
        let rim = c.CreateSpriteVisual()?;
        rim.SetRelativeSizeAdjustment(Vector2 { X: 1.0, Y: 1.0 })?;
        let band = c.CreatePathGeometry()?;
        rim.SetClip(&c.CreateGeometricClipWithGeometry(&band)?)?;
        let edge = c.CreateSpriteVisual()?;
        edge.SetRelativeSizeAdjustment(Vector2 { X: 1.0, Y: 1.0 })?;
        let highlight = c.CreateSpriteVisual()?;
        highlight.SetRelativeSizeAdjustment(Vector2 { X: 1.0, Y: 1.0 })?;
        let content = c.CreateContainerVisual()?;
        content.SetRelativeSizeAdjustment(Vector2 { X: 1.0, Y: 1.0 })?;
        let backing = c.CreateContainerVisual()?;
        backing.SetRelativeSizeAdjustment(Vector2 { X: 1.0, Y: 1.0 })?;
        let layers = c.CreateContainerVisual()?;
        layers.SetRelativeSizeAdjustment(Vector2 { X: 1.0, Y: 1.0 })?;
        body.Children()?.InsertAtTop(&glass)?;
        body.Children()?.InsertAtTop(&rim)?;
        body.Children()?.InsertAtTop(&backing)?;
        body.Children()?.InsertAtTop(&layers)?;
        body.Children()?.InsertAtTop(&edge)?;
        body.Children()?.InsertAtTop(&highlight)?;
        holder.Children()?.InsertAtTop(&shadow)?;
        holder.Children()?.InsertAtTop(&body)?;
        holder.Children()?.InsertAtTop(&content)?;
        let plate = Plate(Rc::new(PlateInner {
            holder,
            shadow,
            casters,
            _body: body,
            outline,
            glass,
            rim,
            band,
            backing,
            layers,
            glass_shown: Cell::new(true),
            sized: Cell::new(None),
            shadow_shown: Cell::new(true),
            contrast: Cell::new(false),
            edged: Cell::new(true),
            framed: Cell::new(true),
            edge,
            highlight,
            content,
            ears: RefCell::default(),
            rounding: Cell::new(None),
            setup: Cell::new(Setup {
                material,
                backdrop,
                radius,
                theme,
                scale,
                size: (0.0, 0.0),
            }),
            uses: RefCell::default(),
        }));
        let glass = ui.glass()?;
        {
            // A plate that went keeps its place in memory while it is
            // listed: every page opened leaves some.
            let mut plates = glass.plates.borrow_mut();
            plates.retain(|p| p.strong_count() > 0);
            plates.push(Rc::downgrade(&plate.0));
        }
        plate.apply(ui)?;
        Ok(plate)
    }

    /// The plate: shadow, glass, edge and content, its top-left corner at
    /// its offset.
    pub fn visual(&self) -> &ContainerVisual {
        &self.0.holder
    }

    /// Where what the surface shows goes, above the glass.
    pub fn content(&self) -> &ContainerVisual {
        &self.0.content
    }

    /// Where a picture or a video goes that lies behind the plate's content
    /// in place of its glass (a theme, `04` S6): inside its corners, over
    /// the glass, under its layers and its edge. Hidden in high contrast.
    pub fn backing(&self) -> &ContainerVisual {
        &self.0.backing
    }

    pub fn material(&self) -> Material {
        self.0.setup.get().material
    }

    /// Sizes the plate (DIP).
    pub fn set_size(&self, ui: &Ui, w: f32, h: f32) -> Result<()> {
        self.change(ui, |s| s.size = (w, h))
    }

    /// From now on the whole plate, its shadow and its clip with it, is
    /// as large as [`Plate::visual`]: an animation of that visual's size
    /// (an [`crate::motion::Animated`] on it) resizes the plate as it runs
    /// (the bar's window previews, which go from app to app).
    /// [`Plate::set_size`] still sets the size at rest.
    pub fn follow_size(&self, ui: &Ui) -> Result<()> {
        let p = &self.0;
        let holder: CompositionObject = p.holder.cast()?;
        let motion = ui.motion();
        let same = motion.expression("h.Size", &[("h", &holder)])?;
        let size = HSTRING::from("Size");
        p.outline.StartAnimation(&size, &same)?;
        for caster in &p.casters {
            caster.StartAnimation(&size, &same)?;
        }
        let m = 2.0 * SHADOW_MARGIN;
        let wider = motion.expression(
            &format!("h.Size + Vector2({m:.3}, {m:.3})"),
            &[("h", &holder)],
        )?;
        p.shadow.StartAnimation(&size, &wider)?;
        Ok(())
    }

    /// Its corners follow the height of [`Plate::visual`] from now on, as
    /// [`Plate::follow_size`] does its size: from the first height and
    /// corner to the second, and no further than either. None: they are
    /// [`Plate::set_radius`]'s again.
    pub fn follow_radius(&self, ui: &Ui, between: Option<[(f32, f32); 2]>) -> Result<()> {
        self.0.rounding.set(between);
        self.apply(ui)
    }

    /// For a plate that hangs from an edge with its first `down` DIPs past
    /// it: a curve of its own glass beside each side, `r` in radius, from
    /// the edge into the side. None: no curves. High contrast shows none.
    pub fn set_ears(&self, ui: &Ui, ears: Option<(f32, f32)>) -> Result<()> {
        let p = &self.0;
        for old in p.ears.borrow_mut().drain(..) {
            p.holder.Children()?.Remove(&old)?;
        }
        if let Some((r, down)) = ears {
            for right in [false, true] {
                let ear = ui.compositor().CreateSpriteVisual()?;
                ear.SetSize(Vector2 {
                    X: r + EAR_UNDER,
                    Y: r,
                })?;
                ear.SetOffset(Vector3 {
                    X: if right { -EAR_UNDER } else { -r },
                    Y: down,
                    Z: 0.0,
                })?;
                if right {
                    ear.SetRelativeOffsetAdjustment(Vector3 {
                        X: 1.0,
                        Y: 0.0,
                        Z: 0.0,
                    })?;
                }
                let shape = ui.compositor().CreatePathGeometry()?;
                shape.SetPath(&ui.glass()?.ear(r, right)?)?;
                ear.SetClip(&ui.compositor().CreateGeometricClipWithGeometry(&shape)?)?;
                p.holder.Children()?.InsertAtBottom(&ear)?;
                p.ears.borrow_mut().push(ear);
            }
        }
        self.apply(ui)
    }

    pub fn set_material(&self, ui: &Ui, material: Material) -> Result<()> {
        self.change(ui, |s| s.material = material)
    }

    pub fn set_theme(&self, ui: &Ui, theme: Theme) -> Result<()> {
        self.change(ui, |s| s.theme = theme)
    }

    /// New corners, DIP.
    pub fn set_radius(&self, ui: &Ui, radius: f32) -> Result<()> {
        self.change(ui, |s| s.radius = radius)
    }

    /// Brushes laid over the glass in order, under its edge, inside its
    /// corners: a bar of one colour or two, a shade over it. None: the
    /// glass alone. High contrast shows none of them.
    pub fn set_layers(&self, ui: &Ui, layers: &[CompositionBrush]) -> Result<()> {
        let holder = &self.0.layers;
        holder.Children()?.RemoveAll()?;
        for brush in layers {
            let layer = ui.compositor().CreateSpriteVisual()?;
            layer.SetRelativeSizeAdjustment(Vector2 { X: 1.0, Y: 1.0 })?;
            layer.SetBrush(brush)?;
            holder.Children()?.InsertAtTop(&layer)?;
        }
        Ok(())
    }

    /// Whether its shadow shows (a plate laid on another surface casts
    /// none, `02` §4's base level).
    pub fn show_shadow(&self, shown: bool) -> Result<()> {
        self.0.shadow_shown.set(shown);
        self.0.shadow.SetIsVisible(shown && !self.0.contrast.get())
    }

    /// Whether its edge, its highlight and Liquid's rim show: a whole
    /// window's glass has Windows' own frame round it instead.
    pub fn show_frame(&self, ui: &Ui, shown: bool) -> Result<()> {
        if self.0.framed.replace(shown) != shown {
            self.apply(ui)?;
        }
        Ok(())
    }

    /// Whether the light line along its edge shows (a contrast theme's
    /// always does); its highlight stays.
    pub fn show_edge(&self, ui: &Ui, shown: bool) -> Result<()> {
        if self.0.edged.replace(shown) != shown {
            self.apply(ui)?;
        }
        Ok(())
    }

    /// Whether the glass itself shows: hidden, only the layers over it
    /// show what the plate is (its edge, highlight and shadow stay).
    pub fn show_glass(&self, ui: &Ui, shown: bool) -> Result<()> {
        if self.0.glass_shown.replace(shown) != shown {
            self.apply(ui)?;
        }
        Ok(())
    }

    /// A new monitor scale.
    pub fn set_scale(&self, ui: &Ui, scale: f32) -> Result<()> {
        self.change(ui, |s| s.scale = scale)
    }

    fn change(&self, ui: &Ui, f: impl FnOnce(&mut Setup)) -> Result<()> {
        let mut s = self.0.setup.get();
        f(&mut s);
        if s != self.0.setup.replace(s) {
            self.apply(ui)?;
        }
        Ok(())
    }

    /// Draws the plate as it is set up, in the glass state of now.
    fn apply(&self, ui: &Ui) -> Result<()> {
        let p = &self.0;
        let glass = ui.glass()?;
        glass.taken.take();
        let s = p.setup.get();
        let state = glass.state();
        let (w, h) = s.size;
        let radius = s.radius.min(w.min(h) / 2.0).max(0.0);
        let size = Vector2 { X: w, Y: h };
        // Sizes only when they changed: setting one ends the animation
        // that drives it ([`Plate::follow_size`], or one on its visual),
        // and a plate growing with its holder would stay at rest.
        let resized = p.sized.replace(Some(s.size)) != Some(s.size);
        if resized {
            p.holder.SetSize(size)?;
            p.outline.SetSize(size)?;
        }
        p.outline.SetCornerRadius(Vector2 {
            X: radius,
            Y: radius,
        })?;
        if let Some([(h0, r0), (h1, r1)]) = p.rounding.get() {
            let r = format!(
                "Min(Lerp({r0:.3}, {r1:.3}, Clamp((h.Size.Y - {h0:.3}) / {:.3}, 0, 1)), h.Size.Y / 2)",
                h1 - h0
            );
            let follow = ui.motion().expression(
                &format!("Vector2({r}, {r})"),
                &[("h", &p.holder.cast::<CompositionObject>()?)],
            )?;
            p.outline
                .StartAnimation(&HSTRING::from("CornerRadius"), &follow)?;
        }
        let params = s.material.params(s.theme);

        // The shadows: none in high contrast or when asked for none; cut
        // under glass.
        p.contrast.set(state == State::HighContrast);
        p.shadow
            .SetIsVisible(p.shadow_shown.get() && !p.contrast.get())?;
        let m = SHADOW_MARGIN;
        p.shadow.SetOffset(Vector3 {
            X: -m,
            Y: -m,
            Z: 0.0,
        })?;
        if resized {
            p.shadow.SetSize(Vector2 {
                X: w + 2.0 * m,
                Y: h + 2.0 * m,
            })?;
        }
        let shape = glass.shape(ui, radius, s.scale)?;
        for caster in &p.casters {
            caster.SetOffset(Vector3 { X: m, Y: m, Z: 0.0 })?;
            if resized {
                caster.SetSize(size)?;
            }
            caster
                .Shadow()?
                .cast::<windows::UI::Composition::DropShadow>()?
                .SetMask(&shape)?;
        }
        match params {
            Some(_) => p.shadow.SetEffect(&glass.cut(ui, radius, s.scale)?)?,
            None => p.shadow.SetEffect(None)?,
        }

        // The material, and Liquid's brighter rim over it.
        let fill: CompositionBrush = match (state, params) {
            (State::HighContrast, _) => self.colour(ui, system(COLOR_WINDOW))?,
            (State::Glass, Some(params)) if haze(&params, s.backdrop) == 0.0 => {
                self.colour(ui, params.tint)?
            }
            (State::Glass, Some(params)) => {
                glass.material(ui, &params, s.backdrop, s.scale)?.cast()?
            }
            _ => self.colour(ui, s.material.fallback(s.theme))?,
        };
        p.glass.SetBrush(&fill)?;
        let own = p.glass_shown.get() || state == State::HighContrast;
        p.glass.SetIsVisible(own)?;
        for ear in p.ears.borrow().iter() {
            ear.SetBrush(&fill)?;
            ear.SetIsVisible(own && state != State::HighContrast)?;
        }
        p.layers.SetIsVisible(state != State::HighContrast)?;
        p.backing.SetIsVisible(state != State::HighContrast)?;
        let framed = p.framed.get();
        let rim = framed
            && own
            && matches!(
                params,
                Some(Params {
                    highlight: Highlight::Lens,
                    ..
                })
            )
            && state == State::Glass;
        if rim {
            let band = LENS_BAND.min(radius);
            p.band
                .SetPath(&self.band_path(&glass, w, h, radius, band)?)?;
            p.rim.SetBrush(&glass.rim(s.backdrop)?)?;
        } else {
            p.rim.SetBrush(None)?;
        }
        p.rim.SetIsVisible(rim)?;

        // The edge and the highlight.
        let edge = match (state, params) {
            (State::HighContrast, _) => Edge::Even(system(COLOR_WINDOWTEXT)),
            (_, Some(params)) => params.edge,
            (_, None) => Edge::Even(LINE_SUBTLE.get(s.theme)),
        };
        p.edge.SetBrush(&glass.stroke(ui, edge, radius, s.scale)?)?;
        let edged = p.edged.get() || state == State::HighContrast;
        p.edge.SetIsVisible(framed && edged)?;
        let highlight = match (state, params) {
            (State::HighContrast, _) | (_, None) => None,
            (_, Some(params)) => glass.highlight(ui, params.highlight, radius, s.scale)?,
        };
        p.highlight.SetIsVisible(framed && highlight.is_some())?;
        p.highlight.SetBrush(highlight.as_ref())?;
        p.uses.replace(glass.taken.take());
        glass.sweep();
        Ok(())
    }

    fn colour(&self, ui: &Ui, c: Color) -> Result<CompositionBrush> {
        ui.compositor()
            .CreateColorBrushWithColor(ui_color(c))?
            .cast()
    }

    /// The band along the border, `band` wide.
    fn band_path(
        &self,
        glass: &Glass,
        w: f32,
        h: f32,
        radius: f32,
        band: f32,
    ) -> Result<CompositionPath> {
        let rounded = |x: f32, y: f32, w: f32, h: f32, r: f32| D2D1_ROUNDED_RECT {
            rect: rect(x, y, w.max(0.0), h.max(0.0)),
            radiusX: r.max(0.0),
            radiusY: r.max(0.0),
        };
        // SAFETY: geometry made and combined on this thread; the sink is
        // closed before the path is used.
        let path = unsafe {
            let outer = glass
                .d2d
                .CreateRoundedRectangleGeometry(&rounded(0.0, 0.0, w, h, radius))?;
            let inner = glass.d2d.CreateRoundedRectangleGeometry(&rounded(
                band,
                band,
                w - 2.0 * band,
                h - 2.0 * band,
                radius - band,
            ))?;
            let path = glass.d2d.CreatePathGeometry()?;
            let sink = path.Open()?;
            outer.CombineWithGeometry(&inner, D2D1_COMBINE_MODE_EXCLUDE, None, 0.25, &sink)?;
            sink.Close()?;
            path
        };
        let source: IGeometrySource2D = Geometry(path.cast()?).into();
        CompositionPath::Create(&source)
    }
}

fn drop_shadow(
    c: &Compositor,
    layer: shadow::Layer,
) -> Result<windows::UI::Composition::DropShadow> {
    let s = c.CreateDropShadow()?;
    s.SetBlurRadius(layer.blur)?;
    s.SetOffset(Vector3 {
        X: 0.0,
        Y: layer.y,
        Z: 0.0,
    })?;
    s.SetColor(ui_color(layer.colour.with_alpha(1.0)))?;
    s.SetOpacity(layer.colour.a)?;
    Ok(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Clear is seen through over what is behind the window; Windows'
    /// blurred picture of it comes with the blur asked for, and is all
    /// there is under the others.
    #[test]
    fn clear_over_the_desktop_is_not_what_windows_blurred() {
        let of = |kind, blur| {
            let mut m = Material::new(kind);
            m.overrides.blur = blur;
            haze(&m.params(Theme::Dark).unwrap(), Backdrop::Host)
        };
        assert_eq!(of(Kind::Clear, None), 0.0);
        assert_eq!(of(Kind::Clear, Some(3.0)), 0.5);
        assert_eq!(of(Kind::Clear, Some(6.0)), 1.0);
        for kind in [Kind::Frosted, Kind::Liquid, Kind::Satin, Kind::Smoked] {
            assert_eq!(of(kind, None), 1.0, "{kind:?}");
        }
        let clear = Material::new(Kind::Clear).params(Theme::Dark).unwrap();
        assert_eq!(haze(&clear, Backdrop::Window), 1.0);
    }

    #[test]
    fn overrides_stay_in_the_range_the_material_gives() {
        let mut frosted = Material::new(Kind::Frosted);
        frosted.overrides.blur = Some(100.0);
        assert_eq!(frosted.params(Theme::Dark).unwrap().blur, 40.0);
        frosted.overrides.blur = Some(1.0);
        assert_eq!(frosted.params(Theme::Dark).unwrap().blur, 12.0);
        let mut smoked = Material::new(Kind::Smoked);
        smoked.overrides.tint_strength = Some(0.9);
        assert_eq!(smoked.params(Theme::Light).unwrap().tint.a, 0.70);
        smoked.overrides.blur = Some(500.0);
        assert_eq!(smoked.params(Theme::Dark).unwrap().blur, 64.0);
        let mut clear = Material::new(Kind::Clear);
        clear.overrides.saturation = Some(5.0);
        clear.overrides.noise = Some(-1.0);
        clear.overrides.edge = Some(0.44);
        let p = clear.params(Theme::Dark).unwrap();
        assert_eq!((p.saturation, p.noise), (2.0, 0.0));
        // The strongest stroke takes the value; the other follows.
        let Edge::Gradient { top, bottom } = p.edge else {
            panic!("Clear's edge is a gradient");
        };
        assert!((top.a - 0.44).abs() < 1e-6 && (bottom.a - 0.12).abs() < 1e-6);
        assert_eq!(Material::new(Kind::Solid).params(Theme::Dark), None);
    }

    /// `02` §11: text straight on a window's glass reads at 4.5:1 or more
    /// whatever is behind it, and no more of the glass is covered than that
    /// takes.
    #[test]
    fn the_veil_over_a_windows_glass_is_the_least_text_reads_on() {
        let worst = |m: &Material, theme: Theme, veil: f32| {
            let tint = m.params(theme).unwrap().tint;
            (0..=20)
                .flat_map(|n| {
                    let v = n as f32 / 20.0;
                    let behind = Color {
                        r: v,
                        g: v,
                        b: v,
                        a: 1.0,
                    };
                    let seen = over(BG_BASE.get(theme).with_alpha(veil), over(tint, behind));
                    [TEXT_PRIMARY, TEXT_SECONDARY].map(|t| contrast(t.get(theme), seen))
                })
                .fold(f32::MAX, f32::min)
        };
        for kind in [
            Kind::Clear,
            Kind::Frosted,
            Kind::Liquid,
            Kind::Satin,
            Kind::Smoked,
        ] {
            for theme in [Theme::Dark, Theme::Light] {
                let m = Material::new(kind);
                let veil = veil(&m, theme);
                assert!(worst(&m, theme, veil) >= 4.5, "{kind:?} {theme:?} {veil}");
                assert!(
                    veil == 0.0 || worst(&m, theme, veil - 0.01) < 4.5,
                    "{kind:?} {theme:?}: {veil} is more than it takes"
                );
                assert!(veil < 0.9, "{kind:?} {theme:?}: {veil} shows no glass");
            }
        }
        assert_eq!(veil(&Material::new(Kind::Solid), Theme::Dark), 0.0);
    }

    /// Where the processor draws the screen (no graphics card, no driver
    /// for it, most virtual machines) Windows gives black for what is
    /// behind a window: dark text lay on a black bar there.
    #[test]
    fn glass_shows_only_where_windows_draws_what_is_behind_it() {
        let says = Says {
            high_contrast: false,
            transparency: true,
            saver: false,
            remote: false,
            fast: true,
        };
        assert_eq!(state_for(says), State::Glass);
        for (what, says) in [
            (
                "no card",
                Says {
                    fast: false,
                    ..says
                },
            ),
            (
                "off",
                Says {
                    transparency: false,
                    ..says
                },
            ),
            (
                "saver",
                Says {
                    saver: true,
                    ..says
                },
            ),
            (
                "remote",
                Says {
                    remote: true,
                    ..says
                },
            ),
        ] {
            assert_eq!(state_for(says), State::Fallback, "{what}");
            let contrast = Says {
                high_contrast: true,
                ..says
            };
            assert_eq!(state_for(contrast), State::HighContrast, "{what}");
        }
    }
}
