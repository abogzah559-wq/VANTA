//! [`LevelMeter`] (`06` M5): how loud a sound is, many times a second.
//!
//! A bar round at its ends on a track, as [`super::chart::BarMeter`], but
//! it does not travel to its value: whoever feeds it says how it falls.
//! Parts of it have tones of their own (loud, too loud); a mark stays where
//! it was loudest. One that shows how far a sound was turned down fills
//! from the end edge ([`LevelMeter::from_end`]). Under it the app may have
//! the figures of its scale. Setting it moves a clip: nothing is drawn
//! again.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use windows::core::Result;
use windows::UI::Composition::{
    CompositionRoundedRectangleGeometry, ContainerVisual, SpriteVisual,
};

use super::status::Tone;
use super::{line, line_height, v2, v3, Access, Context, Drawing, Look, Range, Role, Widget};
use crate::layout::{Kind, Leaf, NodeId, Props, Size, Tree};
use crate::scene::Scene;
use crate::surface::ui_color;
use crate::text::Style;
use crate::tokens::chart::{METER_WIDTH, TICK_GAP};
use crate::tokens::{Color, TEXT_PRIMARY, TEXT_TERTIARY};

/// How wide the mark at the loudest is.
const MARK: f32 = 2.0;

/// A meter of a sound's level (see the module). Cloning gives another
/// handle to the same one.
#[derive(Clone)]
pub struct LevelMeter(Rc<Inner>);

struct Inner {
    cx: Rc<Context>,
    node: NodeId,
    root: ContainerVisual,
    name: String,
    high: f32,
    /// From which share each part of it is, and its tone; the first from 0.
    parts: Vec<(f32, Tone)>,
    end: Cell<bool>,
    figures: Rc<RefCell<Vec<(f32, String)>>>,
    /// How far it is filled, and where the mark is, 0 to 1.
    at: Cell<(f32, Option<f32>)>,
    text: RefCell<String>,
    shown: RefCell<Option<Shown>>,
}

struct Shown {
    bar: ContainerVisual,
    clip: CompositionRoundedRectangleGeometry,
    parts: Vec<SpriteVisual>,
    mark: SpriteVisual,
    figures: Option<Drawing>,
    width: Cell<f32>,
}

/// Where what fills `share` of `w` starts and how wide it is, from the
/// start edge or from the end one; round at both ends once there is
/// anything worth a dot.
fn filled(share: f32, w: f32, high: f32, end: bool) -> (f32, f32) {
    let long = if w * share >= high.min(w) / 2.0 {
        (w * share).clamp(high.min(w), w)
    } else {
        0.0
    };
    (if end { w - long } else { 0.0 }, long)
}

impl LevelMeter {
    /// A meter named `name`, its bar `high` DIP. `parts`: from which share
    /// (0 to 1) each of its parts is, in order from 0, and its tone.
    pub fn new(
        cx: &Rc<Context>,
        tree: &mut Tree,
        name: &str,
        high: f32,
        parts: &[(f32, Tone)],
    ) -> Result<Self> {
        let node = leaf(tree, high);
        Ok(Self(Rc::new(Inner {
            cx: Rc::clone(cx),
            node,
            root: cx.ui.compositor().CreateContainerVisual()?,
            name: name.to_owned(),
            high,
            parts: parts.to_vec(),
            end: Cell::new(false),
            figures: Rc::default(),
            at: Cell::new((0.0, None)),
            text: RefCell::default(),
            shown: RefCell::default(),
        })))
    }

    /// It fills from the end edge: how much was taken away.
    #[must_use]
    pub fn from_end(self) -> Self {
        self.0.end.set(true);
        self
    }

    /// With `figures` under it, each at its share. Before it is shown.
    #[must_use]
    pub fn figures(self, tree: &mut Tree, figures: Vec<(f32, String)>) -> Self {
        let me = &self.0;
        let h = me.high + TICK_GAP / 2.0 + line_height(&me.cx, Style::CAPTION);
        tree.set_kind(me.node, measured(h));
        *me.figures.borrow_mut() = figures;
        self
    }

    /// Fills `share` of it (0 to 1), its mark at `mark`; `text` is what
    /// assistive technology hears as its value.
    pub fn set(&self, share: f32, mark: Option<f32>, text: &str) -> Result<()> {
        let me = &self.0;
        let one = |v: f32| {
            if v.is_finite() {
                v.clamp(0.0, 1.0)
            } else {
                0.0
            }
        };
        let to = (one(share), mark.map(one));
        if *me.text.borrow() != text {
            text.clone_into(&mut me.text.borrow_mut());
        }
        if me.at.replace(to) == to {
            return Ok(());
        }
        me.fill()
    }

    /// How far it is filled, 0 to 1.
    pub fn share(&self) -> f32 {
        self.0.at.get().0
    }
}

fn measured(h: f32) -> Kind {
    Kind::Leaf(Leaf::Measured(Rc::new(move |space: Size| {
        let w = if space.w.is_finite() {
            space.w
        } else {
            METER_WIDTH
        };
        Size::new(w, h)
    })))
}

fn leaf(tree: &mut Tree, h: f32) -> NodeId {
    tree.add(measured(h), Props::default())
}

impl Inner {
    fn colour(&self, tone: Tone) -> Color {
        tone.colour(&self.cx)
            .unwrap_or(self.cx.colour(TEXT_TERTIARY))
    }

    /// The clip and the mark where the level is.
    fn fill(&self) -> Result<()> {
        let shown = self.shown.borrow();
        let Some(s) = shown.as_ref() else {
            return Ok(());
        };
        let (cx, w) = (&self.cx, s.width.get());
        let (share, mark) = self.at.get();
        let (from, long) = filled(share, w, self.high, self.end.get());
        s.clip.SetSize(v2(long, self.high))?;
        s.clip.SetOffset(v2(cx.x(from, long, w), 0.0))?;
        // Beside the bar, not in its round end.
        let mark = mark.filter(|m| *m > share);
        s.mark.SetIsVisible(mark.is_some())?;
        if let Some(m) = mark {
            let at = if self.end.get() { 1.0 - m } else { m };
            let at = (at * w - MARK / 2.0).clamp(0.0, (w - MARK).max(0.0));
            s.mark.SetOffset(v3(cx.snap(cx.x(at, MARK, w)), 0.0))?;
        }
        Ok(())
    }

    /// The parts of it over the width.
    fn arrange(&self) -> Result<()> {
        let shown = self.shown.borrow();
        let Some(s) = shown.as_ref() else {
            return Ok(());
        };
        let (cx, w) = (&self.cx, s.width.get());
        s.bar.SetSize(v2(w, self.high))?;
        for (i, part) in s.parts.iter().enumerate() {
            let from = self.parts[i].0 * w;
            let to = self.parts.get(i + 1).map_or(w, |p| p.0 * w);
            let long = (to - from).max(0.0);
            let from = if self.end.get() { w - to } else { from };
            part.SetSize(v2(long, self.high))?;
            part.SetOffset(v3(cx.x(from, long, w), 0.0))?;
        }
        Ok(())
    }
}

impl Widget for LevelMeter {
    fn node(&self) -> NodeId {
        self.0.node
    }

    fn show(&self, tree: &Tree, scene: &mut Scene) -> Result<()> {
        let me = &self.0;
        let cx = &me.cx;
        let c = cx.ui.compositor();
        scene.show(tree, me.node, &me.root)?;
        let r = tree.frame(me.node);
        let first = me.parts.first().map_or(Tone::Accent, |p| p.1);
        let track = cx.plate(Look::new(me.high / 2.0, first.fill(cx), None).flat(), false)?;
        let bar = c.CreateContainerVisual()?;
        me.root.Children()?.InsertAtTop(&bar)?;
        cx.layer(&bar, &track)?;
        let fill = cx.container(&bar)?;
        let clip = c.CreateRoundedRectangleGeometry()?;
        clip.SetCornerRadius(v2(me.high / 2.0, me.high / 2.0))?;
        fill.SetClip(&c.CreateGeometricClipWithGeometry(&clip)?)?;
        let parts = me
            .parts
            .iter()
            .map(|(_, tone)| {
                let brush = c.CreateColorBrushWithColor(ui_color(me.colour(*tone)))?;
                let part = c.CreateSpriteVisual()?;
                part.SetBrush(&brush)?;
                fill.Children()?.InsertAtTop(&part)?;
                Ok(part)
            })
            .collect::<Result<Vec<_>>>()?;
        let mark = c.CreateSpriteVisual()?;
        mark.SetBrush(&c.CreateColorBrushWithColor(ui_color(cx.colour(TEXT_PRIMARY)))?)?;
        mark.SetSize(v2(MARK, me.high))?;
        bar.Children()?.InsertAtTop(&mark)?;
        let figures = if me.figures.borrow().is_empty() {
            None
        } else {
            let (cx, figures) = (Rc::clone(cx), Rc::clone(&me.figures));
            let end = me.end.get();
            Some(Drawing::new(
                &me.cx,
                &me.root,
                (r.w, r.h),
                Box::new(move |dc, size| {
                    let (w, colour) = (size.Width, cx.colour(TEXT_TERTIARY));
                    let middle = size.Height - line_height(&cx, Style::CAPTION) / 2.0;
                    for (at, text) in figures.borrow().iter() {
                        let tw = cx.measure(text, Style::CAPTION);
                        let at = if end { 1.0 - at } else { *at } * w - tw / 2.0;
                        let at = at.clamp(0.0, (w - tw).max(0.0));
                        line(&cx, dc, text, Style::CAPTION, colour, at, middle, tw, w)?;
                    }
                    Ok(())
                }),
            )?)
        };
        *me.shown.borrow_mut() = Some(Shown {
            bar,
            clip,
            parts,
            mark,
            figures,
            width: Cell::new(r.w),
        });
        me.arrange()?;
        me.fill()
    }

    fn place(&self, tree: &Tree) -> Result<()> {
        let me = &self.0;
        let r = tree.frame(me.node);
        let resized = match me.shown.borrow().as_ref() {
            Some(s) => {
                if let Some(d) = &s.figures {
                    d.resize(&me.cx, (r.w, r.h))?;
                }
                s.width.replace(r.w) != r.w
            }
            None => false,
        };
        if resized {
            me.arrange()?;
            me.fill()?;
        }
        Ok(())
    }

    fn access(&self, out: &mut Vec<Access>) {
        let me = &self.0;
        let mut a = Access::new(me.node, Role::ProgressBar, me.name.clone());
        a.range = Some(Range {
            min: 0.0,
            max: 1.0,
            value: f64::from(me.at.get().0),
            step: 0.0,
        });
        a.value = Some(me.text.borrow().clone());
        out.push(a);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_level_fills_from_its_own_edge_and_stays_round() {
        assert_eq!(filled(0.0, 200.0, 8.0, false), (0.0, 0.0));
        assert_eq!(filled(0.5, 200.0, 8.0, false), (0.0, 100.0));
        assert_eq!(
            filled(0.001, 200.0, 8.0, false),
            (0.0, 0.0),
            "nothing worth a dot"
        );
        assert_eq!(filled(0.03, 200.0, 8.0, false), (0.0, 8.0));
        assert_eq!(filled(0.25, 200.0, 8.0, true), (150.0, 50.0));
        assert_eq!(filled(1.0, 200.0, 8.0, true), (0.0, 200.0));
        // Narrower than it is high.
        assert_eq!(filled(0.5, 6.0, 8.0, false), (0.0, 6.0));
    }
}
