//! The colour behind a page, over the island's glass: what plays takes its
//! artwork's, a call Discord's two, a message its sender's. Strong at the
//! panel's foot and gone at its top, where the panel joins the screen's
//! edge.

use std::cell::Cell;
use std::rc::Rc;

use vanta_ui::motion::Animated;
use vanta_ui::surface::Surface;
use vanta_ui::tokens::motion::POP;
use vanta_ui::tokens::Color;
use vanta_ui::widgets::picture::{draw_pixels, Pixels};
use vanta_ui::Ui;
use windows::core::{Interface, Result};
use windows::Foundation::Size;
use windows::UI::Composition::{CompositionStretch, ContainerVisual, SpriteVisual};
use windows_numerics::Vector2;

use super::tokens::island as t;

/// What is behind a page.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Field {
    #[default]
    Nothing,
    Music(Color),
    Call,
    Message(Color),
}

/// From 0 to 1 as `v` goes from `a` to `b`, slow at both ends.
fn step(a: f32, b: f32, v: f32) -> f32 {
    let x = ((v - a) / (b - a)).clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

impl Field {
    /// Its colour at `u` from the start and `v` from the top, 0 to 1.
    fn at(self, u: f32, v: f32) -> Color {
        match self {
            Field::Nothing => vanta_ui::widgets::CLEAR,
            Field::Music(c) => {
                let much = 0.10 + 0.86 * step(0.05, 1.0, v) * (1.0 - 0.42 * step(0.0, 1.0, u));
                c.with_alpha(much)
            }
            Field::Call => {
                let k = step(0.20, 0.86, u);
                let (a, b) = (t::CALL_START, t::CALL_END);
                let mix = |a: f32, b: f32| a + (b - a) * k;
                Color {
                    r: mix(a.r, b.r),
                    g: mix(a.g, b.g),
                    b: mix(a.b, b.b),
                    a: 0.16 + 0.70 * step(0.0, 0.95, v),
                }
            }
            Field::Message(c) => {
                c.with_alpha(0.92 * (1.0 - step(0.0, 0.85, u)) * (0.35 + 0.65 * step(0.0, 1.0, v)))
            }
        }
    }

    /// It, `w` by `h` pixels; `turned` starts it at the right.
    fn pixels(self, (w, h): (u32, u32), turned: bool) -> Pixels {
        let mut bgra = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h {
            for x in 0..w {
                let u = (x as f32 + 0.5) / w as f32;
                let u = if turned { 1.0 - u } else { u };
                let c = self.at(u, (y as f32 + 0.5) / h as f32);
                let byte = |v: f32| (v.clamp(0.0, 1.0) * c.a * 255.0).round() as u8;
                bgra.extend([byte(c.b), byte(c.g), byte(c.r), byte(1.0)]);
            }
        }
        Pixels {
            width: w,
            height: h,
            bgra,
        }
    }
}

/// How fine it is drawn: the compositor makes it as large as the panel.
const FINE: (u32, u32) = (160, 72);

/// One page's colour.
pub struct Tint {
    field: Rc<Cell<Field>>,
    surface: Surface,
    moves: Animated,
}

impl Tint {
    /// In `parent`, as large as it, not seen yet; `turned` in a
    /// right-to-left island.
    pub fn new(ui: &Ui, parent: &ContainerVisual, turned: bool) -> Result<Self> {
        let field: Rc<Cell<Field>> = Rc::default();
        let paints = Rc::clone(&field);
        let (w, h) = (FINE.0 as f32, FINE.1 as f32);
        let surface = ui.surfaces().create(
            Size {
                Width: w,
                Height: h,
            },
            1.0,
            Box::new(move |dc, _| {
                let pixels = paints.get().pixels(FINE, turned);
                draw_pixels(dc, &pixels, (0.0, 0.0, w, h))
            }),
        )?;
        surface.brush().SetStretch(CompositionStretch::Fill)?;
        let sprite: SpriteVisual = ui.compositor().CreateSpriteVisual()?;
        sprite.SetRelativeSizeAdjustment(Vector2 { X: 1.0, Y: 1.0 })?;
        sprite.SetBrush(surface.brush())?;
        parent.Children()?.InsertAtTop(&sprite)?;
        let moves = Animated::new(ui.motion(), &sprite.cast()?)?;
        moves.opacity(0.0, None)?;
        Ok(Self {
            field,
            surface,
            moves,
        })
    }

    /// It is `field` from now on.
    pub fn set(&self, field: Field) -> Result<()> {
        if self.field.replace(field) != field {
            self.surface.paint()?;
        }
        Ok(())
    }

    /// Seen or not, at once or as the panel springs.
    pub fn show(&self, on: bool, at_once: bool) -> Result<()> {
        let on = on && self.field.get() != Field::Nothing;
        self.moves
            .opacity(if on { 1.0 } else { 0.0 }, (!at_once).then_some(POP))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vanta_ui::tokens::WHITE;

    /// The curves beside the panel's top are glass alone: a strong colour
    /// there would end at their edge.
    #[test]
    fn its_colour_is_at_the_foot_and_hardly_at_the_top() {
        let c = t::CALL_END;
        for field in [Field::Music(c), Field::Call] {
            for u in [0.0, 0.5, 1.0] {
                let (top, foot) = (field.at(u, 0.0).a, field.at(u, 1.0).a);
                assert!(top <= 0.2 && foot >= 0.5, "{field:?} {u}: {top} {foot}");
            }
        }
        // A message's is at its start, where the sender is.
        let m = Field::Message(c);
        assert!(m.at(0.0, 1.0).a > 0.9 && m.at(1.0, 1.0).a == 0.0);
    }

    #[test]
    fn it_turns_round_in_arabic() {
        let m = Field::Message(WHITE);
        let (ltr, rtl) = (m.pixels((8, 2), false), m.pixels((8, 2), true));
        let px = |p: &Pixels, x: usize| p.bgra[x * 4 + 3];
        assert_eq!(px(&ltr, 0), px(&rtl, 7));
        assert!(px(&ltr, 0) > px(&ltr, 7));
    }
}
