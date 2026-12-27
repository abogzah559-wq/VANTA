//! The Glass page (`02` §3): the five materials and Solid, each in a card
//! over the same test pattern sliding by. Choosing a card stops or starts
//! the pattern; with reduced motion it starts stopped, and built again
//! (another theme or language, glass turned off) it stays as it was.
//!
//! The pattern is a stage, not a movement of the interface: it slides at
//! one speed for as long as it runs (a spring would come to rest), on the
//! compositor, so it costs the page no painting and no CPU. Glass over it
//! is made again every frame, which is what the page is there to show.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use vanta_ui::glass::{Backdrop, Kind as Material, Material as Glass, Plate};
use vanta_ui::layout::{Kind, Leaf, NodeId, Props, Size, Stack, Tree};
use vanta_ui::scene::Scene;
use vanta_ui::surface::{d2d, Surface};
use vanta_ui::tokens::typography::CAPTION;
use vanta_ui::tokens::{
    radius, space, Color, Theme, ACCENT_DEFAULT, BG_INSET, DANGER, INFO, OK, TEXT_PRIMARY, WARN,
};
use vanta_ui::Ui;
use windows::core::{Result, HSTRING};
use windows::Foundation::Size as WinSize;
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_END_CLOSED,
};
use windows::Win32::Graphics::Direct2D::ID2D1DeviceContext;
use windows::UI::Composition::{
    AnimationController, AnimationIterationBehavior, CompositionRoundedRectangleGeometry,
    ContainerVisual, SpriteVisual,
};
use windows_numerics::{Vector2, Vector3};

use super::{motion, plate, rect, Control, Drawn, Kit, Plates};
use crate::i18n::{tr, trf};

/// The materials, in `02` §3's order: three to a row.
const MATERIALS: [Material; 6] = Material::ALL;
const COLUMNS: usize = 3;
/// The pattern: bands at 45°, each this wide across, in five colours, a
/// light line along the start of each.
const BAND: f32 = 48.0;
const BANDS: [Color; 5] = [ACCENT_DEFAULT, INFO, OK, WARN, DANGER];
const LINE: f32 = 2.0;
/// It repeats after five bands, and slides that far in this long.
const PERIOD: f32 = BAND * 5.0;
const SLIDE: Duration = Duration::from_secs(8);
/// A stage starts under the card's title and one line of numbers.
const STAGE_TOP: f32 = motion::ABOUT_TOP + CAPTION.line + space::CARD_GAP;
/// Room between a stage's edge and its plate.
const STAGE_INSET: f32 = space::SCALE[6];
/// A stage is nested in its card: the card's radius less its padding
/// (`02` §4), none at all with today's tokens.
const STAGE_RADIUS: f32 = if radius::LG > space::CARD_PADDING {
    radius::LG - space::CARD_PADDING
} else {
    0.0
};

pub(super) struct Nodes {
    cards: Vec<NodeId>,
}

pub(super) struct Page {
    ui: Rc<Ui>,
    stages: Vec<Stage>,
    playing: Cell<bool>,
    /// One pattern for every stage, drawn at the biggest stage's size.
    pattern: Surface,
    drawn_for: Cell<(f32, f32)>,
}

/// A card's stage: the pattern sliding under the card's plate.
struct Stage {
    card: NodeId,
    holder: ContainerVisual,
    outline: CompositionRoundedRectangleGeometry,
    pattern: SpriteVisual,
    plate: Plate,
}

impl Page {
    pub(super) fn nodes(tree: &mut Tree, page: NodeId) -> Nodes {
        let mut cards = Vec::new();
        for _ in 0..MATERIALS.len() / COLUMNS {
            let row = tree.add(
                Kind::Stack(Stack::row().gap(space::CARD_GAP)),
                Props::flex(1.0),
            );
            for _ in 0..COLUMNS {
                let card = tree.add(Kind::Leaf(Leaf::Fixed(Size::ZERO)), Props::flex(1.0));
                tree.append(row, card);
                cards.push(card);
            }
            tree.append(page, row);
        }
        Nodes { cards }
    }

    /// The cards' titles, in the page's order.
    pub(super) fn titles() -> Vec<&'static str> {
        MATERIALS.iter().map(|&m| name(m)).collect()
    }

    pub(super) fn show(
        kit: &Kit,
        tree: &Tree,
        scene: &mut Scene,
        drawn: &mut Vec<Drawn>,
        nodes: Nodes,
        plates: &Plates,
        playing: bool,
    ) -> Result<(Self, Vec<Control>)> {
        let c = kit.ui.compositor();
        // Drawn at its size once the stages are placed.
        let pattern = kit.ui.surfaces().create(
            WinSize {
                Width: 1.0,
                Height: 1.0,
            },
            kit.scale,
            Box::new(paint_pattern),
        )?;
        let mut controls = Vec::new();
        let mut stages = Vec::new();
        for (&card, &kind) in nodes.cards.iter().zip(&MATERIALS) {
            let theme = kit.theme;
            let paint = kit.card(name(kind), &numbers(kind, theme), move |dc, size| {
                // The stage's well, under the pattern.
                let (x, y, w, h) = stage_rect(size.Width, size.Height);
                plate(
                    dc,
                    rect(x, y, w, h),
                    STAGE_RADIUS,
                    BG_INSET.get(theme),
                    None,
                )
            });
            let (d, control) = kit.control(tree, scene, card, paint, plates)?;
            let holder = c.CreateContainerVisual()?;
            let outline = c.CreateRoundedRectangleGeometry()?;
            outline.SetCornerRadius(Vector2 {
                X: STAGE_RADIUS,
                Y: STAGE_RADIUS,
            })?;
            holder.SetClip(&c.CreateGeometricClipWithGeometry(&outline)?)?;
            let sprite = c.CreateSpriteVisual()?;
            sprite.SetBrush(pattern.brush())?;
            holder.Children()?.InsertAtTop(&sprite)?;
            let p = Plate::new(
                &kit.ui,
                Glass::new(kind),
                Backdrop::Window,
                // A small card's radius (`02` §4). It floats over the stage
                // with its own shadow, so it is not nested in it.
                radius::MD,
                theme,
                kit.scale,
            )?;
            holder.Children()?.InsertAtTop(p.visual())?;
            d.sprite.Children()?.InsertAtTop(&holder)?;
            drawn.push(d);
            controls.push(control);
            stages.push(Stage {
                card,
                holder,
                outline,
                pattern: sprite,
                plate: p,
            });
        }
        let page = Self {
            ui: Rc::clone(&kit.ui),
            stages,
            playing: Cell::new(false),
            pattern,
            drawn_for: Cell::new((0.0, 0.0)),
        };
        page.place(tree)?;
        page.slide(kit.rtl())?;
        if !playing {
            page.pause()?;
        }
        Ok((page, controls))
    }

    pub(super) fn cards(&self) -> Vec<NodeId> {
        self.stages.iter().map(|s| s.card).collect()
    }

    /// The layout changed: the stages and plates go where they now belong.
    pub(super) fn place(&self, tree: &Tree) -> Result<()> {
        let mut biggest = (0.0f32, 0.0f32);
        for stage in &self.stages {
            let r = tree.frame(stage.card);
            let (x, y, w, h) = stage_rect(r.w, r.h);
            stage.holder.SetOffset(Vector3 { X: x, Y: y, Z: 0.0 })?;
            let size = Vector2 { X: w, Y: h };
            stage.holder.SetSize(size)?;
            stage.outline.SetSize(size)?;
            stage.pattern.SetSize(Vector2 {
                X: w + PERIOD,
                Y: h,
            })?;
            biggest = (biggest.0.max(w), biggest.1.max(h));
            let inset = STAGE_INSET.min(w / 4.0).min(h / 4.0);
            stage.plate.visual().SetOffset(Vector3 {
                X: inset,
                Y: inset,
                Z: 0.0,
            })?;
            stage
                .plate
                .set_size(&self.ui, w - 2.0 * inset, h - 2.0 * inset)?;
        }
        let want = (biggest.0.ceil() + PERIOD, biggest.1.ceil());
        if self.drawn_for.replace(want) != want {
            let scale = self.pattern.scale();
            self.pattern.resize(
                WinSize {
                    Width: want.0,
                    Height: want.1,
                },
                scale,
            )?;
        }
        Ok(())
    }

    /// A card was chosen: the pattern stops, or starts again.
    pub(super) fn invoke(&self, _i: usize) -> Result<()> {
        if self.playing.get() {
            self.pause()
        } else {
            self.resume()
        }
    }

    /// Whether the pattern is sliding.
    pub fn playing(&self) -> bool {
        self.playing.get()
    }

    /// Sets every stage's pattern sliding towards the start edge, one
    /// period in `SLIDE`, round and round at one speed.
    fn slide(&self, rtl: bool) -> Result<()> {
        let c = self.ui.compositor();
        let a = c.CreateScalarKeyFrameAnimation()?;
        let linear = c.CreateLinearEasingFunction()?;
        let (from, to) = if rtl { (-PERIOD, 0.0) } else { (0.0, -PERIOD) };
        a.InsertKeyFrameWithEasingFunction(0.0, from, &linear)?;
        a.InsertKeyFrameWithEasingFunction(1.0, to, &linear)?;
        a.SetDuration(SLIDE.into())?;
        a.SetIterationBehavior(AnimationIterationBehavior::Forever)?;
        for stage in &self.stages {
            stage
                .pattern
                .StartAnimation(&HSTRING::from("Offset.X"), &a)?;
        }
        self.playing.set(true);
        Ok(())
    }

    fn pause(&self) -> Result<()> {
        self.each(|c| c.Pause())?;
        self.playing.set(false);
        Ok(())
    }

    fn resume(&self) -> Result<()> {
        self.each(|c| c.Resume())?;
        self.playing.set(true);
        Ok(())
    }

    /// Runs `f` on every stage's slide.
    fn each(&self, f: impl Fn(&AnimationController) -> Result<()>) -> Result<()> {
        for stage in &self.stages {
            if let Ok(c) = stage
                .pattern
                .TryGetAnimationController(&HSTRING::from("Offset.X"))
            {
                f(&c)?;
            }
        }
        Ok(())
    }
}

/// A material's name.
fn name(m: Material) -> &'static str {
    match m {
        Material::Clear => tr("Clear"),
        Material::Frosted => tr("Frosted"),
        Material::Liquid => tr("Liquid"),
        Material::Satin => tr("Satin"),
        Material::Smoked => tr("Smoked"),
        Material::Solid => tr("Solid"),
    }
}

/// What a material is made of, in `theme`.
fn numbers(m: Material, theme: Theme) -> String {
    match Glass::new(m).params(theme) {
        Some(p) => trf(
            "Blur {} DIP · Saturation {}% · Tint {}%",
            &[
                &p.blur.round(),
                &(p.saturation * 100.0).round(),
                &(p.tint.a * 100.0).round(),
            ],
        ),
        None => tr("No glass: the surface's own colour").to_owned(),
    }
}

/// The stage in a card `w` × `h`: x, y, width, height.
fn stage_rect(w: f32, h: f32) -> (f32, f32, f32, f32) {
    let pad = space::CARD_PADDING;
    (
        pad,
        STAGE_TOP,
        (w - 2.0 * pad).max(0.0),
        (h - STAGE_TOP - pad).max(0.0),
    )
}

/// The test pattern: bands at 45° in five colours, each with a light line
/// along its start, repeating every five bands across.
fn paint_pattern(dc: &ID2D1DeviceContext, size: WinSize) -> Result<()> {
    let (w, h) = (size.Width, size.Height);
    // SAFETY: drawing calls on a context between BeginDraw and EndDraw;
    // each sink is closed before its geometry is drawn.
    unsafe {
        let factory = dc.GetFactory()?;
        let band = |x: f32, width: f32| -> Result<_> {
            let g = factory.CreatePathGeometry()?;
            let sink = g.Open()?;
            sink.BeginFigure(Vector2 { X: x, Y: h }, D2D1_FIGURE_BEGIN_FILLED);
            sink.AddLines(&[
                Vector2 { X: x + width, Y: h },
                Vector2 {
                    X: x + width + h,
                    Y: 0.0,
                },
                Vector2 { X: x + h, Y: 0.0 },
            ]);
            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
            sink.Close()?;
            Ok(g)
        };
        let line = dc.CreateSolidColorBrush(&d2d(TEXT_PRIMARY.dark), None)?;
        // From far enough before the start that the slant covers the
        // corner, a whole number of periods so the bands are where every
        // stage expects them.
        let mut x = -((h / PERIOD).ceil() + 1.0) * PERIOD;
        let mut i = 0;
        while x < w {
            let fill = dc.CreateSolidColorBrush(&d2d(BANDS[i % BANDS.len()]), None)?;
            dc.FillGeometry(&band(x, BAND)?, &fill, None);
            dc.FillGeometry(&band(x, LINE)?, &line, None);
            i += 1;
            x += BAND;
        }
    }
    Ok(())
}
