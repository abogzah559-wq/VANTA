//! A picture made of pixels: a program's icon beside its name. It fills
//! the box of the size it is given (a square unless [`Picture::sized`]), scaled with high-quality cubic
//! interpolation; nothing shows until it has pixels. To assistive
//! technology it is nothing: what it pictures is named beside it.
//!
//! `#![allow(unsafe_code)]`: the bitmap is made and drawn with Direct2D
//! calls between `BeginDraw` and `EndDraw`.
#![allow(unsafe_code)]

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use windows::core::{Interface, Result};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_PIXEL_FORMAT, D2D_RECT_F, D2D_SIZE_U,
};
use windows::Win32::Graphics::Direct2D::{
    ID2D1Bitmap1, ID2D1DeviceContext, D2D1_BITMAP_BRUSH_PROPERTIES1, D2D1_BITMAP_OPTIONS_NONE,
    D2D1_BITMAP_PROPERTIES1, D2D1_EXTEND_MODE_CLAMP, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC,
    D2D1_ROUNDED_RECT,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::UI::Composition::SpriteVisual;
use windows_numerics::Matrix3x2;

use super::{Context, Drawing, Widget};
use crate::layout::{Kind, Leaf, NodeId, Props, Rect, Size, Tree};
use crate::scene::Scene;
use crate::tokens::widget::SWATCH_DISABLED;

/// Pixels: rows of blue, green, red and alpha bytes, the colours already
/// multiplied by the alpha.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pixels {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
}

/// `p` on the graphics card, one of its pixels to one of `dc`'s; none when
/// its pixels do not make its size.
fn bitmap(dc: &ID2D1DeviceContext, p: &Pixels) -> Result<Option<(ID2D1Bitmap1, f32)>> {
    if p.width == 0 || p.height == 0 || p.bgra.len() < (p.width * p.height * 4) as usize {
        return Ok(None);
    }
    let (mut dpi, mut _y) = (96.0, 96.0);
    // SAFETY: the bitmap is made from `p.bgra`, which outlives the call and
    // holds `height` rows of `width * 4` bytes.
    let made = unsafe {
        dc.GetDpi(&mut dpi, &mut _y);
        dc.CreateBitmap(
            D2D_SIZE_U {
                width: p.width,
                height: p.height,
            },
            Some(p.bgra.as_ptr().cast()),
            p.width * 4,
            &D2D1_BITMAP_PROPERTIES1 {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: dpi,
                dpiY: dpi,
                bitmapOptions: D2D1_BITMAP_OPTIONS_NONE,
                colorContext: std::mem::ManuallyDrop::new(None),
            },
        )?
    };
    Ok(Some((made, 96.0 / dpi)))
}

/// Draws the middle of `p` that has the shape of `(x, y, w, h)` (DIPs)
/// into it, its corners round by `radius`, as [`draw_pixels`].
pub fn draw_pixels_round(
    dc: &ID2D1DeviceContext,
    p: &Pixels,
    (x, y, w, h): (f32, f32, f32, f32),
    radius: f32,
) -> Result<()> {
    let Some((bitmap, dips)) = bitmap(dc, p)? else {
        return Ok(());
    };
    let (pw, ph) = (p.width as f32 * dips, p.height as f32 * dips);
    let scale = (w / pw).max(h / ph);
    let place = Matrix3x2 {
        M11: scale,
        M12: 0.0,
        M21: 0.0,
        M22: scale,
        M31: x + (w - pw * scale) / 2.0,
        M32: y + (h - ph * scale) / 2.0,
    };
    let looks = D2D1_BITMAP_BRUSH_PROPERTIES1 {
        extendModeX: D2D1_EXTEND_MODE_CLAMP,
        extendModeY: D2D1_EXTEND_MODE_CLAMP,
        interpolationMode: D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC,
    };
    let shape = D2D1_ROUNDED_RECT {
        rect: D2D_RECT_F {
            left: x,
            top: y,
            right: x + w,
            bottom: y + h,
        },
        radiusX: radius,
        radiusY: radius,
    };
    // SAFETY: drawn on a context between BeginDraw and EndDraw, with a
    // brush made for it here.
    unsafe {
        let brush = dc.CreateBitmapBrush(&bitmap, Some(&looks), None)?;
        brush.SetTransform(&place);
        dc.FillRoundedRectangle(&shape, &brush);
    }
    Ok(())
}

/// Draws `p` filling `(x, y, w, h)` (DIPs) on `dc`, between its
/// `BeginDraw` and `EndDraw`, scaled with high-quality cubic interpolation;
/// pixels that do not make their size draw nothing.
pub fn draw_pixels(
    dc: &ID2D1DeviceContext,
    p: &Pixels,
    (x, y, w, h): (f32, f32, f32, f32),
) -> Result<()> {
    let Some((bitmap, _)) = bitmap(dc, p)? else {
        return Ok(());
    };
    // SAFETY: drawn on a context between BeginDraw and EndDraw.
    unsafe {
        dc.DrawBitmap(
            &bitmap,
            Some(&D2D_RECT_F {
                left: x,
                top: y,
                right: x + w,
                bottom: y + h,
            }),
            1.0,
            D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC,
            None,
            None,
        );
    }
    Ok(())
}

/// A picture (see the module). Cloning gives another handle to the same
/// one.
#[derive(Clone)]
pub struct Picture(Rc<Inner>);

struct Inner {
    cx: Rc<Context>,
    node: NodeId,
    pixels: Rc<RefCell<Option<Rc<Pixels>>>>,
    shown: RefCell<Option<(SpriteVisual, Drawing)>>,
    frame: Cell<Rect>,
    dimmed: Cell<bool>,
}

impl Picture {
    /// A picture `size` DIPs square.
    pub fn new(cx: &Rc<Context>, tree: &mut Tree, size: f32) -> Self {
        Self::sized(cx, tree, size, size)
    }

    /// A picture `width` by `height` DIPs.
    pub fn sized(cx: &Rc<Context>, tree: &mut Tree, width: f32, height: f32) -> Self {
        let node = tree.add(
            Kind::Leaf(Leaf::Fixed(Size::new(width, height))),
            Props::default(),
        );
        Self(Rc::new(Inner {
            cx: Rc::clone(cx),
            node,
            pixels: Rc::default(),
            shown: RefCell::default(),
            frame: Cell::default(),
            dimmed: Cell::new(false),
        }))
    }

    /// Shown as what cannot be chosen (`on`): at the opacity a colour
    /// shown disabled has, still itself (an app beside its greyed name).
    pub fn set_dimmed(&self, on: bool) -> Result<()> {
        self.0.dimmed.set(on);
        match self.0.shown.borrow().as_ref() {
            Some((sprite, _)) => sprite.SetOpacity(self.opacity()),
            None => Ok(()),
        }
    }

    fn opacity(&self) -> f32 {
        if self.0.dimmed.get() {
            SWATCH_DISABLED
        } else {
            1.0
        }
    }

    /// The pixels it shows.
    pub fn pixels(&self) -> Option<Rc<Pixels>> {
        self.0.pixels.borrow().clone()
    }

    /// Its visual, once shown.
    pub fn visual(&self) -> Option<SpriteVisual> {
        self.0.shown.borrow().as_ref().map(|(s, _)| s.clone())
    }

    /// Where it is in its window, DIPs, once shown.
    pub fn frame(&self) -> Rect {
        self.0.frame.get()
    }

    /// Shows `pixels` (none: nothing); drawn again only when they differ.
    pub fn set_pixels(&self, pixels: Option<Rc<Pixels>>) -> Result<()> {
        {
            let mut now = self.0.pixels.borrow_mut();
            let same = match (now.as_ref(), pixels.as_ref()) {
                (Some(a), Some(b)) => Rc::ptr_eq(a, b) || a == b,
                (None, None) => true,
                _ => false,
            };
            if same {
                return Ok(());
            }
            *now = pixels;
        }
        match self.0.shown.borrow().as_ref() {
            Some((_, drawing)) => drawing.repaint(),
            None => Ok(()),
        }
    }
}

impl Widget for Picture {
    fn node(&self) -> NodeId {
        self.0.node
    }

    fn show(&self, tree: &Tree, scene: &mut Scene) -> Result<()> {
        let me = &self.0;
        let r = tree.frame(me.node);
        me.frame.set(tree.absolute(me.node));
        let sprite = me.cx.ui.compositor().CreateSpriteVisual()?;
        let pixels = Rc::clone(&me.pixels);
        let drawing = Drawing::new(
            &me.cx,
            &sprite.cast()?,
            (r.w, r.h),
            Box::new(move |dc, size| match pixels.borrow().as_ref() {
                Some(p) => draw_pixels(dc, p, (0.0, 0.0, size.Width, size.Height)),
                None => Ok(()),
            }),
        )?;
        sprite.SetOpacity(self.opacity())?;
        scene.show(tree, me.node, &sprite.cast()?)?;
        *me.shown.borrow_mut() = Some((sprite, drawing));
        Ok(())
    }

    fn place(&self, tree: &Tree) -> Result<()> {
        let me = &self.0;
        if let Some((_, drawing)) = me.shown.borrow().as_ref() {
            let r = tree.frame(me.node);
            me.frame.set(tree.absolute(me.node));
            drawing.resize(&me.cx, (r.w, r.h))?;
        }
        Ok(())
    }
}
