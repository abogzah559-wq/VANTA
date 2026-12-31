//! Drawing surfaces: Direct2D content on composition surfaces.
//!
//! A [`Surface`] keeps the function that paints it, so it can be painted
//! again when its size or scale changes or when the graphics device was
//! replaced ([`Surfaces::redraw_all`]). Painting happens only then: there
//! is no frame loop, and [`Surfaces::redraws`] counts every paint so a test
//! can check that nothing is drawn at rest.
//!
//! `#![allow(unsafe_code)]`: the surface interop interface and Direct2D are
//! COM calls with no safe wrapper.
#![allow(unsafe_code)]

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use windows::core::{Interface, Result};
use windows::Foundation::Size;
use windows::Graphics::DirectX::{DirectXAlphaMode, DirectXPixelFormat};
use windows::Win32::Foundation::{POINT, SIZE};
use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;
use windows::Win32::Graphics::Direct2D::ID2D1DeviceContext;
use windows::Win32::System::WinRT::Composition::ICompositionDrawingSurfaceInterop;
use windows::UI::Composition::{CompositionDrawingSurface, CompositionSurfaceBrush};
use windows_numerics::Matrix3x2;

use crate::device::Device;
use crate::tokens::Color;

/// What paints a surface: the drawing context (in DIPs, already cleared)
/// and the surface's size in DIPs.
pub type Paint = Box<dyn Fn(&ID2D1DeviceContext, Size) -> Result<()>>;

/// A Direct2D colour from a token colour.
pub fn d2d(c: Color) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: c.r,
        g: c.g,
        b: c.b,
        a: c.a,
    }
}

/// A colour for composition brushes.
pub fn ui_color(c: Color) -> windows::UI::Color {
    let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    windows::UI::Color {
        A: byte(c.a),
        R: byte(c.r),
        G: byte(c.g),
        B: byte(c.b),
    }
}

/// Every live surface of one device, to repaint them all after the device
/// was replaced.
pub struct Surfaces {
    device: Rc<Device>,
    live: RefCell<Vec<Weak<Inner>>>,
    redraws: Rc<Cell<u64>>,
}

/// Content drawn once and kept by the compositor.
#[derive(Clone)]
pub struct Surface(Rc<Inner>);

struct Inner {
    device: Rc<Device>,
    /// Drawn by the device for small ones.
    small: Cell<bool>,
    surface: RefCell<CompositionDrawingSurface>,
    brush: CompositionSurfaceBrush,
    /// Size in DIPs and the scale (physical pixels per DIP).
    size: Cell<Size>,
    scale: Cell<f32>,
    paint: Paint,
    redraws: Rc<Cell<u64>>,
    /// Where the ink of the texts it was last painted with reaches, DIPs
    /// from its top-left corner (see `crate::clip`).
    ink: Cell<Option<crate::layout::Rect>>,
    /// Text scrolls in it (a field's): what passes its sides is out of
    /// view.
    scrolls: Cell<bool>,
}

/// Pixels for `dips` at `scale`, at least one. A size within a
/// thousandth of a pixel over whole pixels is those pixels: a frame snapped
/// to them carries a float's error (22.400002 DIPs at 1.25), and one more
/// row would make the brush shrink the drawing to fit it.
pub fn pixels(dips: f32, scale: f32) -> i32 {
    ((dips * scale - 1e-3).ceil() as i32).max(1)
}

/// What is drawn on, `w` by `h` pixels.
fn sheet(device: &Device, small: bool, w: i32, h: i32) -> Result<CompositionDrawingSurface> {
    device.graphics(small).CreateDrawingSurface(
        Size {
            Width: w as f32,
            Height: h as f32,
        },
        DirectXPixelFormat::B8G8R8A8UIntNormalized,
        DirectXAlphaMode::Premultiplied,
    )
}

impl Surfaces {
    pub fn new(device: Rc<Device>) -> Self {
        Self {
            device,
            live: RefCell::new(Vec::new()),
            redraws: Rc::default(),
        }
    }

    /// Paints of this set's surfaces so far.
    pub fn redraws(&self) -> u64 {
        self.redraws.get()
    }

    /// This set's surfaces alive now. On WARP each is about 130 KB of
    /// private bytes, whatever its size.
    pub fn live(&self) -> usize {
        self.live
            .borrow()
            .iter()
            .filter(|w| w.strong_count() > 0)
            .count()
    }

    pub fn device(&self) -> &Rc<Device> {
        &self.device
    }

    /// A surface of `size` DIPs at `scale`, painted by `paint` now and
    /// whenever it has to be painted again.
    pub fn create(&self, size: Size, scale: f32, paint: Paint) -> Result<Surface> {
        let (w, h) = (pixels(size.Width, scale), pixels(size.Height, scale));
        let small = self.device.is_small(w, h);
        let surface = sheet(&self.device, small, w, h)?;
        let brush = self
            .device
            .compositor()
            .CreateSurfaceBrushWithSurface(&surface)?;
        let inner = Rc::new(Inner {
            device: Rc::clone(&self.device),
            small: Cell::new(small),
            surface: RefCell::new(surface),
            brush,
            size: Cell::new(size),
            scale: Cell::new(scale),
            paint,
            redraws: Rc::clone(&self.redraws),
            ink: Cell::new(None),
            scrolls: Cell::new(false),
        });
        let mut live = self.live.borrow_mut();
        live.retain(|w| w.strong_count() > 0);
        live.push(Rc::downgrade(&inner));
        drop(live);
        let s = Surface(inner);
        self.paint_or_recover(&s)?;
        Ok(s)
    }

    /// Paints `s`; when that fails because the device was lost, replaces
    /// the device and paints every surface.
    pub fn paint_or_recover(&self, s: &Surface) -> Result<()> {
        match s.paint() {
            Ok(()) => Ok(()),
            Err(e) => {
                if self.device.recover_if_lost()? {
                    self.redraw_all()
                } else {
                    Err(e)
                }
            }
        }
    }

    /// Paints every live surface again (after the device was replaced).
    /// One that fails does not stop the others; the first error is returned.
    pub fn redraw_all(&self) -> Result<()> {
        self.each(Surface::paint)
    }

    /// Makes and paints every live surface again apart from all that was
    /// drawn before, which goes. The compositor lays drawings into large
    /// textures, each with a drawing context. One stays as long as any
    /// drawing is in it, and not every one goes when its last is gone: they
    /// go with what made them.
    pub fn gather(&self) -> Result<()> {
        self.device.start_anew()?;
        self.each(|s| s.renew(s.size(), s.scale()))
    }

    /// `each` of every live surface: one that fails does not stop the
    /// others; the first error is returned.
    fn each(&self, each: impl Fn(&Surface) -> Result<()>) -> Result<()> {
        let live: Vec<Rc<Inner>> = self
            .live
            .borrow()
            .iter()
            .filter_map(Weak::upgrade)
            .collect();
        let mut first = Ok(());
        for inner in live {
            let done = each(&Surface(inner));
            if first.is_ok() {
                first = done;
            }
        }
        first
    }
}

impl Surface {
    /// The brush to put on a sprite visual.
    pub fn brush(&self) -> &CompositionSurfaceBrush {
        &self.0.brush
    }

    pub fn size(&self) -> Size {
        self.0.size.get()
    }

    /// Where the ink of the texts it was last painted with reaches, DIPs
    /// from its top-left corner; none: no text.
    pub fn ink(&self) -> Option<crate::layout::Rect> {
        self.0.ink.get()
    }

    /// Text scrolls in it: what passes its sides is out of view, not cut
    /// (the render tests' reading; see `crate::clip`).
    pub fn set_scrolls(&self, scrolls: bool) {
        self.0.scrolls.set(scrolls);
    }

    pub fn scale(&self) -> f32 {
        self.0.scale.get()
    }

    /// The size in physical pixels.
    pub fn pixel_size(&self) -> (i32, i32) {
        let (size, scale) = (self.size(), self.scale());
        (pixels(size.Width, scale), pixels(size.Height, scale))
    }

    /// A new size or scale; painted again. The same size and scale change
    /// nothing. One it cannot have leaves it as it was, to be asked again.
    pub fn resize(&self, size: Size, scale: f32) -> Result<()> {
        if size == self.size() && scale == self.scale() {
            return Ok(());
        }
        let (cx, cy) = (pixels(size.Width, scale), pixels(size.Height, scale));
        let small = self.0.device.is_small(cx, cy);
        if small == self.0.small.get() {
            let interop: ICompositionDrawingSurfaceInterop = self.0.surface.borrow().cast()?;
            // SAFETY: a plain call on the surface, on its UI thread.
            unsafe { interop.Resize(SIZE { cx, cy })? };
            self.0.size.set(size);
            self.0.scale.set(scale);
            return self.paint();
        }
        // The other device's from now on.
        self.renew(size, scale)
    }

    /// Painted at `size` and `scale` on a new sheet: the one shown stays
    /// until this one is painted.
    fn renew(&self, size: Size, scale: f32) -> Result<()> {
        let (cx, cy) = (pixels(size.Width, scale), pixels(size.Height, scale));
        let small = self.0.device.is_small(cx, cy);
        let next = sheet(&self.0.device, small, cx, cy)?;
        self.0.surface.replace(next.clone());
        self.0.small.set(small);
        self.0.size.set(size);
        self.0.scale.set(scale);
        let painted = self.paint();
        self.0.brush.SetSurface(&next)?;
        painted
    }

    /// Paints the whole surface with its paint function.
    pub fn paint(&self) -> Result<()> {
        let interop: ICompositionDrawingSurfaceInterop = self.0.surface.borrow().cast()?;
        let scale = self.scale();
        // SAFETY: BeginDraw and EndDraw are paired on every path, and
        // `offset` lives through the call.
        unsafe {
            let mut offset = POINT::default();
            let dc: ID2D1DeviceContext = interop.BeginDraw(None, &mut offset)?;
            self.0.redraws.set(self.0.redraws.get() + 1);
            // Drawing is in DIPs; the surface may sit in an atlas at `offset`
            // (pixels).
            dc.SetDpi(96.0 * scale, 96.0 * scale);
            dc.SetTransform(&Matrix3x2::translation(
                offset.x as f32 / scale,
                offset.y as f32 / scale,
            ));
            dc.Clear(Some(&D2D1_COLOR_F::default()));
            let (w, h) = self.pixel_size();
            crate::clip::painting(
                (offset.x as f32 / scale, offset.y as f32 / scale),
                crate::layout::Size::new(w as f32 / scale, h as f32 / scale),
                self.0.scrolls.get(),
            );
            let painted = (self.0.paint)(&dc, self.size());
            self.0.ink.set(crate::clip::painted());
            let ended = interop.EndDraw();
            painted.and(ended)
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use windows::core::{IUnknown, Interface};
    use windows::Foundation::Size;
    use windows::UI::Composition::{CompositionDrawingSurface, CompositionGraphicsDevice};

    use super::{pixels, Surface};
    use crate::ui::Ui;

    /// How many hold `what`.
    fn holders(what: &CompositionGraphicsDevice) -> u32 {
        let it: &IUnknown = &what.cast().unwrap();
        // SAFETY: one reference taken and given back; both calls say how
        // many are left.
        unsafe {
            (Interface::vtable(it).AddRef)(it.as_raw());
            // The one of `it` is not another's.
            (Interface::vtable(it).Release)(it.as_raw()) - 1
        }
    }

    /// The textures a window's drawings were in stayed after it, empty: one
    /// more every round or two, nine after six rounds.
    #[test]
    fn what_was_drawn_before_goes_with_what_made_it() {
        let ui = Ui::new().unwrap();
        let draw = |width: f32, height: f32| {
            let size = Size {
                Width: width,
                Height: height,
            };
            let s = ui.surfaces().create(size, 1.25, Box::new(|_, _| Ok(())));
            s.unwrap()
        };
        // A bar's small ones, and one of the other device's.
        let stay: Vec<Surface> = vec![draw(40.0, 24.0), draw(200.0, 24.0), draw(900.0, 600.0)];
        let shown: Vec<_> = stay.iter().map(|s| s.brush().clone()).collect();
        let window: Vec<Surface> = (0..300).map(|_| draw(160.0, 24.0)).collect();
        let made_by = [true, false].map(|small| ui.device().graphics(small));
        assert!(made_by.iter().all(|m| holders(m) > 1));
        drop(window);
        ui.surfaces().gather().unwrap();
        ui.run_until(|| false, Duration::from_millis(300)).unwrap();
        // Nobody has them any more but this test.
        assert_eq!(made_by.each_ref().map(holders), [1, 1]);
        // The same brushes show the same sizes, painted once more.
        for (s, brush) in stay.iter().zip(&shown) {
            assert_eq!(s.brush(), brush);
            let its: CompositionDrawingSurface = brush.Surface().unwrap().cast().unwrap();
            assert_eq!(its, *s.0.surface.borrow());
            let (w, h) = s.pixel_size();
            let size = its.SizeInt32().unwrap();
            assert_eq!((size.Width, size.Height), (w, h));
        }
    }

    #[test]
    fn a_frame_snapped_to_pixels_takes_those_pixels() {
        // A label from 42.4 to 64.8 DIPs at 1.25: 28 rows, though the
        // float says a hair more.
        assert_eq!(pixels(64.8f32 - 42.4f32, 1.25), 28);
        assert_eq!(pixels(22.400_002, 1.25), 28);
        assert_eq!(pixels(22.41, 1.25), 29);
        assert_eq!(pixels(1016.0, 1.25), 1270);
        assert_eq!(pixels(0.0, 1.25), 1);
    }
}
