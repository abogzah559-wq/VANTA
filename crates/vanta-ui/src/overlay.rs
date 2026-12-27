//! What a window draws over its content: the focus ring (`02` §4: 2 px of
//! `accent` 2 px out from the element, its corners following the
//! element's; it shrinks with its element while that is held down) and the
//! access keys on show, each a key cap (`micro`, `r.xs`) under its element
//! as Windows places keytips, grey on any page as Windows' are, coming and
//! going with `m.pop`.
//!
//! `#![allow(unsafe_code)]`: Direct2D drawing calls.
#![allow(unsafe_code)]

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use windows::core::{Interface, Result};
use windows::Foundation::Size as WinSize;
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::Direct2D::{ID2D1DeviceContext, D2D1_ROUNDED_RECT};
use windows::UI::Composition::{
    CompositionColorBrush, CompositionRoundedRectangleGeometry, CompositionSpriteShape,
    ContainerVisual, ShapeVisual, SpriteVisual,
};
use windows_numerics::{Vector2, Vector3};

use crate::input::{Ring, Tip};
use crate::layout::{snap, Direction, Rect};
use crate::motion::{Animated, SNAP};
use crate::surface::{d2d, ui_color, Surface};
use crate::text::{Para, Style};
use crate::tokens::motion::PRESS_SCALE;
use crate::tokens::typography::MICRO;
use crate::tokens::{focus, radius, space, Color, Theme, ACCENT_DEFAULT, BG_BASE, TEXT_SECONDARY};
use crate::ui::{tell, Ui};

pub(crate) struct Overlay {
    /// Above the window's content.
    layer: ContainerVisual,
    /// Clips the ring to where its element shows.
    holder: ContainerVisual,
    /// The popup's visual the ring is in, when its element is in one
    /// (see [`Overlay::ring_in`]).
    ring_host: RefCell<Option<ContainerVisual>>,
    ring: ShapeVisual,
    /// The ring's scale, for a press.
    press: Animated,
    geometry: CompositionRoundedRectangleGeometry,
    shape: CompositionSpriteShape,
    stroke: CompositionColorBrush,
    /// The ring as drawn, and the scale it was drawn at.
    ringed: Cell<Option<(Ring, f32)>>,
    tips: RefCell<Vec<Shown>>,
    tipped: RefCell<Option<Tipped>>,
}

/// The access keys as drawn, in what theme, at what scale, in a window of
/// what size.
type Tipped = (Vec<Tip>, Theme, f32, (f32, f32));

/// An access key on show.
struct Shown {
    sprite: SpriteVisual,
    motion: Animated,
    _surface: Surface,
    key: char,
    rect: Rect,
}

/// Key tips come out of their element, above them, and go back into it.
const OUT_OF_ELEMENT: Vector2 = Vector2 { X: 0.0, Y: -1.0 };

fn v2(x: f32, y: f32) -> Vector2 {
    Vector2 { X: x, Y: y }
}

fn v3(x: f32, y: f32) -> Vector3 {
    Vector3 { X: x, Y: y, Z: 0.0 }
}

impl Overlay {
    /// The overlay at the top of `root`.
    pub(crate) fn new(ui: &Ui, root: &ContainerVisual) -> Result<Self> {
        let c = ui.compositor();
        let layer = c.CreateContainerVisual()?;
        let holder = c.CreateContainerVisual()?;
        holder.SetClip(&c.CreateInsetClip()?)?;
        holder.SetIsVisible(false)?;
        let ring = c.CreateShapeVisual()?;
        let geometry = c.CreateRoundedRectangleGeometry()?;
        let shape = c.CreateSpriteShapeWithGeometry(&geometry)?;
        let stroke = c.CreateColorBrushWithColor(ui_color(ACCENT_DEFAULT))?;
        shape.SetStrokeBrush(&stroke)?;
        ring.Shapes()?.Append(&shape)?;
        holder.Children()?.InsertAtTop(&ring)?;
        layer.Children()?.InsertAtTop(&holder)?;
        root.Children()?.InsertAtTop(&layer)?;
        let press = Animated::new(ui.motion(), &ring.cast()?)?;
        Ok(Self {
            layer,
            holder,
            ring_host: RefCell::default(),
            ring,
            press,
            geometry,
            shape,
            stroke,
            ringed: Cell::new(None),
            tips: RefCell::default(),
            tipped: RefCell::default(),
        })
    }

    /// Puts the ring in `host`, a popup window's (in the window's DIPs
    /// too), where its element shows; over the window's content when
    /// none.
    pub(crate) fn ring_in(&self, host: Option<&ContainerVisual>) -> Result<()> {
        if self.ring_host.borrow().as_ref() == host {
            return Ok(());
        }
        if let Ok(parent) = self.holder.Parent() {
            parent.Children()?.Remove(&self.holder)?;
        }
        host.unwrap_or(&self.layer)
            .Children()?
            .InsertAtTop(&self.holder)?;
        *self.ring_host.borrow_mut() = host.cloned();
        Ok(())
    }

    /// The ring's colour: the accent (`02` §4).
    pub(crate) fn colour(&self, accent: Color) -> Result<()> {
        self.stroke.SetColor(ui_color(accent))
    }

    /// Shows the ring round `ring`'s element, or hides it. A press on the
    /// same element springs as the element does (`m.snap`; at once with
    /// reduced motion).
    pub(crate) fn ring(&self, ring: Option<Ring>, scale: f32, reduced: bool) -> Result<()> {
        let now = ring.map(|r| (r, scale));
        let before = self.ringed.replace(now);
        if before == now {
            return Ok(());
        }
        let drawn = self.draw_ring(ring, before, scale, reduced);
        if drawn.is_err() {
            // Drawn whole at the next asking.
            self.ringed.set(None);
            let _ = self.holder.SetIsVisible(false);
        }
        drawn
    }

    /// Draws `ring` where `before` was.
    fn draw_ring(
        &self,
        ring: Option<Ring>,
        before: Option<(Ring, f32)>,
        scale: f32,
        reduced: bool,
    ) -> Result<()> {
        let Some(r) = ring else {
            return self.holder.SetIsVisible(false);
        };
        let s = if r.pressed { PRESS_SCALE } else { 1.0 };
        let s = Vector3 { X: s, Y: s, Z: 1.0 };
        let same = before.is_some_and(|(b, at)| {
            (b.rect, b.radius, b.clip, at) == (r.rect, r.radius, r.clip, scale)
        });
        if same {
            return self.press.scale(s, (!reduced).then_some(SNAP));
        }
        self.press.scale(s, None)?;
        let px = 1.0 / scale;
        let reach = (focus::GAP_PX + focus::RING_PX) * px;
        // The stroke is centred on the geometry's edge.
        let middle = (focus::GAP_PX + focus::RING_PX / 2.0) * px;
        let (clip, rect) = (r.clip, r.rect);
        self.holder.SetOffset(v3(clip.x, clip.y))?;
        self.holder.SetSize(v2(clip.w, clip.h))?;
        self.ring
            .SetOffset(v3(rect.x - clip.x - reach, rect.y - clip.y - reach))?;
        self.ring
            .SetSize(v2(rect.w + 2.0 * reach, rect.h + 2.0 * reach))?;
        self.ring
            .SetCenterPoint(v3(reach + rect.w / 2.0, reach + rect.h / 2.0))?;
        self.geometry
            .SetOffset(v2(reach - middle, reach - middle))?;
        self.geometry
            .SetSize(v2(rect.w + 2.0 * middle, rect.h + 2.0 * middle))?;
        let corner = r.radius + middle;
        self.geometry.SetCornerRadius(v2(corner, corner))?;
        self.shape.SetStrokeThickness(focus::RING_PX * px)?;
        self.holder.SetIsVisible(true)
    }

    /// The ring's outer edge, when it shows.
    pub(crate) fn ring_rect(&self) -> Option<Rect> {
        let (r, scale) = self.ringed.get()?;
        let reach = (focus::GAP_PX + focus::RING_PX) / scale;
        Some(Rect::new(
            r.rect.x - reach,
            r.rect.y - reach,
            r.rect.w + 2.0 * reach,
            r.rect.h + 2.0 * reach,
        ))
    }

    /// Shows `tips` (none: hides them) in a window `window` DIPs large. A
    /// new one comes out of its element with `m.pop` and one that goes
    /// leaves back into it (`02` §5's entering and leaving); one that only
    /// moved is moved at once.
    pub(crate) fn tips(
        &self,
        ui: &Ui,
        tips: &[Tip],
        theme: Theme,
        scale: f32,
        window: (f32, f32),
    ) -> Result<()> {
        let now = (tips.to_vec(), theme, scale, window);
        let before = self.tipped.replace(Some(now.clone()));
        if before.as_ref() == Some(&now) {
            return Ok(());
        }
        let drawn = self.draw_tips(ui, tips, before, theme, scale, window);
        if drawn.is_err() {
            self.tipped.replace(None);
        }
        drawn
    }

    /// Draws `tips` where those of `before` were.
    fn draw_tips(
        &self,
        ui: &Ui,
        tips: &[Tip],
        before: Option<Tipped>,
        theme: Theme,
        scale: f32,
        window: (f32, f32),
    ) -> Result<()> {
        let children = self.layer.Children()?;
        let mut old: Vec<Shown> = self.tips.borrow_mut().drain(..).collect();
        // Drawn in another theme or at another scale: they go at once.
        if before.is_some_and(|(_, t, s, _)| (t, s) != (theme, scale)) {
            for shown in old.drain(..) {
                children.Remove(&shown.sprite)?;
            }
        }
        let mut shown = Vec::with_capacity(tips.len());
        if !tips.is_empty() {
            let text = ui.text()?;
            let para = Para::new(Direction::Ltr).single_line();
            // Whole pixels, so the edges and the letter stay sharp.
            let whole = |v: f32| (v * scale).round() / scale;
            let h = whole(MICRO.line + 2.0 * space::SCALE[0]);
            let reach = (focus::GAP_PX + focus::RING_PX) / scale;
            for (i, tip) in tips.iter().enumerate() {
                let key = tip.key.to_string();
                let measured = text.measure(&key, Style::MICRO, para, f32::INFINITY)?;
                let w = (((measured.w + 2.0 * space::SCALE[1]) * scale).ceil() / scale).max(h);
                let others: Vec<Rect> = tips
                    .iter()
                    .enumerate()
                    .filter(|&(j, _)| j != i)
                    .map(|(_, t)| t.rect)
                    .collect();
                let (x, y) = place(tip.rect, (w, h), &others, window, reach);
                let rect = Rect::new(snap(x, scale), snap(y, scale), w, h);
                if let Some(k) = old.iter().position(|s| s.key == tip.key) {
                    let kept = old.remove(k);
                    if kept.rect != rect {
                        kept.motion.offset(v3(rect.x, rect.y), None)?;
                        kept.motion.size(v2(rect.w, rect.h), None)?;
                    }
                    shown.push(Shown { rect, ..kept });
                    continue;
                }
                let paint_text = Rc::clone(&text);
                let surface = ui.surfaces().create(
                    WinSize {
                        Width: w,
                        Height: h,
                    },
                    scale,
                    Box::new(move |dc, size| {
                        key_cap(dc, size, TEXT_SECONDARY.get(theme))?;
                        let layout = paint_text.layout(&key, Style::MICRO, para, f32::INFINITY)?;
                        let s = layout.size();
                        layout.draw(
                            dc,
                            (size.Width - s.w) / 2.0,
                            (size.Height - s.h) / 2.0,
                            BG_BASE.get(theme),
                        )
                    }),
                )?;
                let sprite = ui.compositor().CreateSpriteVisual()?;
                sprite.SetBrush(surface.brush())?;
                sprite.SetOffset(v3(rect.x, rect.y))?;
                sprite.SetSize(v2(rect.w, rect.h))?;
                children.InsertAtTop(&sprite)?;
                let motion = Animated::new(ui.motion(), &sprite.cast()?)?;
                motion.enter(OUT_OF_ELEMENT, 0)?;
                shown.push(Shown {
                    sprite,
                    motion,
                    _surface: surface,
                    key: tip.key,
                    rect,
                });
            }
        }
        for gone in old {
            let (children, sprite, surface) = (children.clone(), gone.sprite, gone._surface);
            gone.motion.leave(OUT_OF_ELEMENT, 0, move || {
                tell(children.Remove(&sprite));
                drop(surface);
            })?;
        }
        *self.tips.borrow_mut() = shown;
        Ok(())
    }

    /// The access keys on show and where.
    pub(crate) fn tip_rects(&self) -> Vec<(char, Rect)> {
        self.tips.borrow().iter().map(|s| (s.key, s.rect)).collect()
    }
}

/// Where a key tip `w` × `h` goes for an element at `owner`, as Windows
/// places keytips: centred under it; when there it would cover another
/// element that has an access key or leave the window, over the owner.
/// Either way `reach` (the focus ring's) away from the owner's bottom
/// edge, so it never cuts a focus ring or sits on a border.
fn place(
    owner: Rect,
    (w, h): (f32, f32),
    others: &[Rect],
    window: (f32, f32),
    reach: f32,
) -> (f32, f32) {
    let x = (owner.x + (owner.w - w) / 2.0).clamp(0.0, (window.0 - w).max(0.0));
    let bottom = owner.y + owner.h;
    let below = Rect::new(x, bottom + reach, w, h);
    let covers = others.iter().any(|&o| crosses(o, below));
    let y = if covers || below.y + h > window.1 {
        bottom - reach - h
    } else {
        below.y
    };
    (x, y.clamp(0.0, (window.1 - h).max(0.0)))
}

/// `a` and `b` share some area.
fn crosses(a: Rect, b: Rect) -> bool {
    a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h
}

/// A key cap filling `size` with `fill`.
fn key_cap(dc: &ID2D1DeviceContext, size: WinSize, fill: Color) -> Result<()> {
    let corner = radius::XS.min(size.Height / 2.0);
    let whole = D2D1_ROUNDED_RECT {
        rect: D2D_RECT_F {
            left: 0.0,
            top: 0.0,
            right: size.Width,
            bottom: size.Height,
        },
        radiusX: corner,
        radiusY: corner,
    };
    // SAFETY: drawing calls on a context between BeginDraw and EndDraw.
    unsafe {
        let fill = dc.CreateSolidColorBrush(&d2d(fill), None)?;
        dc.FillRoundedRectangle(&whole, &fill);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const WINDOW: (f32, f32) = (400.0, 300.0);

    #[test]
    fn a_key_tip_goes_under_its_element_when_there_is_room() {
        let owner = Rect::new(100.0, 50.0, 80.0, 30.0);
        assert_eq!(place(owner, (18.0, 18.0), &[], WINDOW, 4.0), (131.0, 84.0));
    }

    #[test]
    fn it_goes_over_its_element_when_under_it_is_another_or_the_edge() {
        let owner = Rect::new(100.0, 50.0, 80.0, 30.0);
        let next = Rect::new(100.0, 90.0, 80.0, 30.0);
        assert_eq!(
            place(owner, (18.0, 18.0), &[next], WINDOW, 4.0),
            (131.0, 58.0)
        );
        // Beside, not under: no matter.
        let beside = Rect::new(200.0, 80.0, 80.0, 30.0);
        assert_eq!(
            place(owner, (18.0, 18.0), &[beside], WINDOW, 4.0),
            (131.0, 84.0)
        );
        let low = Rect::new(100.0, 270.0, 80.0, 30.0);
        assert_eq!(place(low, (18.0, 18.0), &[], WINDOW, 4.0), (131.0, 278.0));
    }

    #[test]
    fn it_stays_in_the_window_sideways() {
        let edge = Rect::new(-4.0, 50.0, 10.0, 30.0);
        assert_eq!(place(edge, (18.0, 18.0), &[], WINDOW, 4.0).0, 0.0);
        let far = Rect::new(395.0, 50.0, 10.0, 30.0);
        assert_eq!(place(far, (18.0, 18.0), &[], WINDOW, 4.0).0, 382.0);
    }
}
