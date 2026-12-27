//! A frame of a game drawn by code, for what is shown over a game: the
//! Overlay and Island pages' stages (`07` P9) and the Gallery's Preview
//! page. It is a picture, so it is the same in both themes and is not
//! mirrored right to left.

#![allow(unsafe_code)]

use vanta_ui::layout::Size;
use vanta_ui::surface::d2d;
use vanta_ui::tokens::{Theme, Token, ACCENT_DEFAULT, BG_INSET, BG_RAISED};
use vanta_ui::widgets::rect;
use windows::core::Result;
use windows::Win32::Graphics::Direct2D::Common::D2D1_GRADIENT_STOP;
use windows::Win32::Graphics::Direct2D::{
    ID2D1DeviceContext, D2D1_ELLIPSE, D2D1_EXTEND_MODE_CLAMP, D2D1_GAMMA_2_2,
    D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES,
};
use windows_numerics::Vector2;

/// A sky that sweeps from the accent at its top left into the dark, and
/// two ranges of hills against it, over the whole of `size`.
pub fn paint(dc: &ID2D1DeviceContext, size: Size) -> Result<()> {
    let (w, h) = (size.w, size.h);
    let dark = |token: Token| d2d(token.get(Theme::Dark));
    let stops = [
        D2D1_GRADIENT_STOP {
            position: 0.0,
            color: d2d(ACCENT_DEFAULT),
        },
        D2D1_GRADIENT_STOP {
            position: 1.0,
            color: dark(BG_INSET),
        },
    ];
    let hill = |x: f32, y: f32, rx: f32, ry: f32| D2D1_ELLIPSE {
        point: Vector2 { X: x * w, Y: y * h },
        radiusX: rx * w,
        radiusY: ry * h,
    };
    // SAFETY: drawing calls on a context between BeginDraw and EndDraw.
    unsafe {
        let collection =
            (**dc).CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)?;
        let sky = dc.CreateLinearGradientBrush(
            &D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                startPoint: Vector2 { X: 0.0, Y: 0.0 },
                endPoint: Vector2 { X: w * 0.6, Y: h },
            },
            None,
            &collection,
        )?;
        dc.FillRectangle(&rect(0.0, 0.0, w, h), &sky);
        let far = dc.CreateSolidColorBrush(&d2d(ACCENT_DEFAULT.with_alpha(0.3)), None)?;
        dc.FillEllipse(&hill(0.78, 1.02, 0.42, 0.42), &far);
        dc.FillEllipse(&hill(0.18, 1.08, 0.36, 0.38), &far);
        let near = dc.CreateSolidColorBrush(&dark(BG_RAISED), None)?;
        dc.FillEllipse(&hill(0.42, 1.24, 0.62, 0.42), &near);
    }
    Ok(())
}
