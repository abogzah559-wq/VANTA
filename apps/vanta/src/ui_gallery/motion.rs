//! The Motion page (`02` §5): the four springs side by side, implicit
//! animations, a change mid-flight beside Windows' own spring, and content
//! entering and leaving, all under the motion the header chose.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use vanta_ui::layout::{Kind, Leaf, NodeId, Props, Size, Stack, Tree};
use vanta_ui::motion::{Animated, Motion, Spring, GENTLE, MOVE, SNAP};
use vanta_ui::scene::Scene;
use vanta_ui::surface::{ui_color, Paint, Surface};
use vanta_ui::text::Style;
use vanta_ui::tokens::motion::{LEAVE_SHARE, POP, REDUCED_FADE, STAGGER};
use vanta_ui::tokens::typography::{CAPTION, TITLE};
use vanta_ui::tokens::{
    radius, space, Color, Theme, ACCENT_DEFAULT, BG_INSET, BG_OVERLAY, LINE_STRONG, LINE_SUBTLE,
    TEXT_PRIMARY, TEXT_SECONDARY, TEXT_TERTIARY,
};
use windows::core::{Interface, Result, HSTRING};
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::Direct2D::ID2D1DeviceContext;
use windows::UI::Composition::{SpriteVisual, Visual};
use windows_numerics::{Vector2, Vector3};

use super::{pixel, plate, polyline, rect, Control, Drawn, Kit, Plates};
use crate::i18n::{tr, trf};

/// Where a card's description starts: under its title.
pub(super) const ABOUT_TOP: f32 = space::CARD_PADDING + TITLE.line + space::SCALE[1];
/// Where a card's moving parts start: under two lines of description.
const STAGE_TOP: f32 = ABOUT_TOP + 2.0 * CAPTION.line + space::CARD_GAP;

/// The springs of `02` §5: what each is called and what it moves.
const SPRINGS: [(Spring, &str, &str); 4] = [
    (SNAP, "Snap", "Toggles, checkmarks, presses"),
    (MOVE, "Move", "Moves, resizes, the selection indicator"),
    (POP, "Pop", "Menus, popovers, toasts, the island"),
    (GENTLE, "Gentle", "Page transitions, large reflow"),
];
/// The springs card: one lane per spring under one line of description.
const LANES_TOP: f32 = ABOUT_TOP + CAPTION.line + space::CARD_GAP;
const LANE: f32 = 52.0;
const SPRINGS_HEIGHT: f32 = LANES_TOP + 4.0 * LANE + space::SCALE[3];
/// A lane: the spring's name and use, its track, its curve, its numbers.
const LABEL: f32 = 280.0;
const PLOT: f32 = 120.0;
const NUMBERS: f32 = 148.0;
/// How thick a lane's track is.
const TRACK: f32 = 6.0;
/// How long a curve shows, in seconds.
const PLOT_SPAN: f32 = 0.6;

const BALL: f32 = 20.0;
/// How long after setting off the two balls are called back.
const CALL_BACK: Duration = Duration::from_millis(120);
/// The items that enter and leave: four in a row, two rows.
const ITEMS: usize = 8;
const ITEM: (f32, f32) = (56.0, 32.0);

/// The page's cards in the layout.
pub(crate) struct Nodes {
    springs: NodeId,
    implicit: NodeId,
    interrupted: NodeId,
    items: NodeId,
}

pub(super) struct Page {
    springs: Springs,
    implicit: Implicit,
    interrupted: Rc<Interrupted>,
    items: Items,
    /// The plates the moving parts are drawn with.
    _plates: Vec<Surface>,
}

impl Page {
    /// Adds the page's cards under `page` (a column).
    pub(super) fn nodes(tree: &mut Tree, page: NodeId) -> Nodes {
        let springs = tree.add(
            Kind::Leaf(Leaf::Fixed(Size::new(0.0, SPRINGS_HEIGHT))),
            Props::default(),
        );
        let row = tree.add(
            Kind::Stack(Stack::row().gap(space::CARD_GAP)),
            Props::flex(1.0),
        );
        let mut card = || {
            let node = tree.add(Kind::Leaf(Leaf::Fixed(Size::ZERO)), Props::flex(1.0));
            tree.append(row, node);
            node
        };
        let (implicit, interrupted, items) = (card(), card(), card());
        tree.append(page, springs);
        tree.append(page, row);
        Nodes {
            springs,
            implicit,
            interrupted,
            items,
        }
    }

    /// The cards' titles, in the page's order.
    pub(super) fn titles() -> [&'static str; 4] {
        [
            tr("Springs"),
            tr("Implicit animations"),
            tr("Interrupted mid-flight"),
            tr("Enter and leave"),
        ]
    }

    /// Shows the cards the layout placed on `plates`, with their moving
    /// parts; and the cards as elements that take input, in order.
    pub(super) fn show(
        kit: &Kit,
        tree: &Tree,
        scene: &mut Scene,
        drawn: &mut Vec<Drawn>,
        nodes: Nodes,
        plates: &Plates,
    ) -> Result<(Self, Vec<Control>)> {
        let mut controls = Vec::new();
        let (accent, accent_brush) = kit.plate(radius::MD, ACCENT_DEFAULT, None)?;
        let (item, item_brush) = kit.plate(
            radius::XS,
            BG_OVERLAY.get(kit.theme),
            Some(LINE_STRONG.get(kit.theme)),
        )?;
        let springs = Springs::show(
            kit,
            Card::show(
                kit,
                tree,
                scene,
                drawn,
                &mut controls,
                plates,
                nodes.springs,
                springs_paint(kit),
            )?,
        )?;
        let implicit = Implicit::show(
            kit,
            Card::show(
                kit,
                tree,
                scene,
                drawn,
                &mut controls,
                plates,
                nodes.implicit,
                kit.card(
                    Self::titles()[1],
                    tr("Set a new place, size or transparency, and the square moves there by itself."),
                    |_, _| Ok(()),
                ),
            )?,
            &accent_brush,
        )?;
        let interrupted = Interrupted::show(
            kit,
            Card::show(
                kit,
                tree,
                scene,
                drawn,
                &mut controls,
                plates,
                nodes.interrupted,
                interrupted_paint(kit),
            )?,
        )?;
        let items = Items::show(
            kit,
            Card::show(
                kit,
                tree,
                scene,
                drawn,
                &mut controls,
                plates,
                nodes.items,
                kit.card(
                    Self::titles()[3],
                    &trf(
                        "Items enter from the direction of travel, {} ms apart, and leave in {}% of the time they take to enter.",
                        &[&(STAGGER * 1000.0).round(), &(LEAVE_SHARE * 100.0).round()],
                    ),
                    |_, _| Ok(()),
                ),
            )?,
            &item_brush,
        )?;
        let page = Self {
            springs,
            implicit,
            interrupted,
            items,
            _plates: vec![accent, item],
        };
        page.place(tree)?;
        Ok((page, controls))
    }

    pub(super) fn cards(&self) -> [NodeId; 4] {
        [
            self.springs.card.node,
            self.implicit.card.node,
            self.interrupted.card.node,
            self.items.card.node,
        ]
    }

    /// The layout changed: the moving parts go where they now belong, at
    /// once.
    pub(super) fn place(&self, tree: &Tree) -> Result<()> {
        self.springs.place(tree)?;
        self.implicit.place(tree)?;
        self.interrupted.place(tree)?;
        self.items.place(tree)
    }

    /// Card `i` was invoked: it sets its parts moving.
    pub(super) fn invoke(&self, i: usize) -> Result<()> {
        match i {
            0 => self.springs.click(),
            1 => self.implicit.click(),
            2 => self.interrupted.click(),
            _ => self.items.click(),
        }
    }
}

/// x from a card's start edge, for something `w` wide, in a card `card`
/// wide: mirrored when the page goes right to left.
fn mirror(rtl: bool, card: f32, x: f32, w: f32) -> f32 {
    if rtl {
        card - x - w
    } else {
        x
    }
}

/// A card of the page: its node, its visual (its moving parts are children
/// of it) and its size.
struct Card {
    node: NodeId,
    sprite: SpriteVisual,
    motion: Rc<Motion>,
    rtl: bool,
    size: Cell<(f32, f32)>,
}

impl Card {
    #[allow(clippy::too_many_arguments)]
    fn show(
        kit: &Kit,
        tree: &Tree,
        scene: &mut Scene,
        drawn: &mut Vec<Drawn>,
        controls: &mut Vec<Control>,
        plates: &Plates,
        node: NodeId,
        paint: Paint,
    ) -> Result<Self> {
        let (d, control) = kit.control(tree, scene, node, paint, plates)?;
        let sprite = d.sprite.clone();
        drawn.push(d);
        controls.push(control);
        Ok(Self {
            node,
            sprite,
            motion: Rc::clone(kit.motion()),
            rtl: kit.rtl(),
            size: Cell::new((0.0, 0.0)),
        })
    }

    /// A moving part, animated.
    fn add(&self, visual: &Visual) -> Result<Animated> {
        self.sprite.Children()?.InsertAtTop(visual)?;
        Animated::new(&self.motion, visual)
    }

    /// `x` from the start edge for something `w` wide.
    fn x(&self, x: f32, w: f32) -> f32 {
        mirror(self.rtl, self.size.get().0, x, w)
    }

    /// Takes its size from the layout; whether it changed.
    fn resized(&self, tree: &Tree) -> bool {
        let r = tree.frame(self.node);
        self.size.replace((r.w, r.h)) != (r.w, r.h)
    }
}

/// A ball `BALL` wide in `colour`.
fn ball(kit: &Kit, colour: Color) -> Result<Visual> {
    let c = kit.ui.compositor();
    let r = BALL / 2.0;
    let geometry = c.CreateEllipseGeometry()?;
    geometry.SetCenter(Vector2 { X: r, Y: r })?;
    geometry.SetRadius(Vector2 { X: r, Y: r })?;
    let shape = c.CreateSpriteShapeWithGeometry(&geometry)?;
    shape.SetFillBrush(&c.CreateColorBrushWithColor(ui_color(colour))?)?;
    let visual = c.CreateShapeVisual()?;
    visual.Shapes()?.Append(&shape)?;
    visual.SetSize(Vector2 { X: BALL, Y: BALL })?;
    visual.cast()
}

/// The four springs, each moving a ball along its lane.
struct Springs {
    card: Card,
    balls: Vec<Animated>,
    at_end: Cell<bool>,
}

fn lane_top(i: usize) -> f32 {
    LANES_TOP + i as f32 * LANE
}

/// Where a lane's track starts and ends, from the start edge.
fn track(w: f32) -> (f32, f32) {
    let start = space::CARD_PADDING + LABEL + space::SCALE[6];
    let end = plot_x(w) - space::SCALE[6];
    (start, end.max(start + BALL))
}

fn plot_x(w: f32) -> f32 {
    numbers_x(w) - space::CARD_GAP - PLOT
}

fn numbers_x(w: f32) -> f32 {
    w - space::CARD_PADDING - NUMBERS
}

impl Springs {
    fn show(kit: &Kit, card: Card) -> Result<Self> {
        let balls = SPRINGS
            .iter()
            .map(|_| card.add(&ball(kit, ACCENT_DEFAULT)?))
            .collect::<Result<Vec<_>>>()?;
        Ok(Self {
            card,
            balls,
            at_end: Cell::new(false),
        })
    }

    fn at(&self, i: usize, end: bool) -> Vector3 {
        let (start, stop) = track(self.card.size.get().0);
        let x = if end { stop - BALL } else { start };
        Vector3 {
            X: self.card.x(x, BALL),
            Y: lane_top(i) + (LANE - BALL) / 2.0,
            Z: 0.0,
        }
    }

    fn place(&self, tree: &Tree) -> Result<()> {
        if self.card.resized(tree) {
            for (i, ball) in self.balls.iter().enumerate() {
                ball.offset(self.at(i, self.at_end.get()), None)?;
            }
        }
        Ok(())
    }

    fn click(&self) -> Result<()> {
        let end = !self.at_end.get();
        self.at_end.set(end);
        for (i, (ball, (spring, ..))) in self.balls.iter().zip(SPRINGS).enumerate() {
            ball.offset(self.at(i, end), Some(spring))?;
        }
        Ok(())
    }
}

fn springs_paint(kit: &Kit) -> Paint {
    let text = Rc::clone(&kit.text);
    let (theme, rtl, para) = (kit.theme, kit.rtl(), kit.para().single_line());
    let lanes: Vec<_> = SPRINGS
        .iter()
        .map(|&(spring, name, usage)| {
            (
                spring,
                tr(name),
                tr(usage),
                trf("Damping {}", &[&format!("{:.2}", spring.damping)]),
                trf("Period {} ms", &[&(spring.period * 1000.0).round()]),
            )
        })
        .collect();
    kit.card(
        Page::titles()[0],
        tr("The four springs of the design system."),
        move |dc, size| {
            let w = size.Width;
            let at = |x: f32, width: f32| mirror(rtl, w, x, width);
            let pad = space::CARD_PADDING;
            let (start, stop) = track(w);
            for (i, (spring, name, usage, damping, period)) in lanes.iter().enumerate() {
                let top = lane_top(i);
                // The name over its use, centred on the lane; the numbers
                // on their lines.
                let name = text.layout(name, Style::BODY_STRONG, para, LABEL)?;
                let usage = text.layout(usage, Style::CAPTION, para, LABEL)?;
                let (first, second) = (name.size().h, usage.size().h);
                let name_top = top + (LANE - first - second) / 2.0;
                let x = at(pad, LABEL);
                name.draw(dc, x, name_top, TEXT_PRIMARY.get(theme))?;
                usage.draw(dc, x, name_top + first, TEXT_SECONDARY.get(theme))?;
                let x = at(numbers_x(w), NUMBERS);
                for (line, (number, height)) in
                    [(damping, first), (period, second)].into_iter().enumerate()
                {
                    let number = text.layout(number, Style::CAPTION, para, NUMBERS)?;
                    let line_top = name_top + if line == 0 { 0.0 } else { first };
                    number.draw(
                        dc,
                        x,
                        line_top + (height - number.size().h) / 2.0,
                        TEXT_SECONDARY.get(theme),
                    )?;
                }
                track_plate(
                    dc,
                    at(start, stop - start),
                    top + LANE / 2.0,
                    stop - start,
                    theme,
                )?;
                plot(
                    dc,
                    *spring,
                    rect(
                        at(plot_x(w), PLOT),
                        top + space::SCALE[2],
                        PLOT,
                        LANE - 2.0 * space::SCALE[2],
                    ),
                    rtl,
                    theme,
                )?;
            }
            Ok(())
        },
    )
}

/// A track `w` long from `x`, centred on `mid`.
fn track_plate(dc: &ID2D1DeviceContext, x: f32, mid: f32, w: f32, theme: Theme) -> Result<()> {
    plate(
        dc,
        rect(x, mid - TRACK / 2.0, w, TRACK),
        radius::XS.min(TRACK / 2.0),
        BG_INSET.get(theme),
        None,
    )
}

/// A spring released at rest over [`PLOT_SPAN`], in `r`: where it starts
/// and its target as lines, its way between them in the accent colour.
/// Time runs towards the end edge.
fn plot(
    dc: &ID2D1DeviceContext,
    spring: Spring,
    r: D2D_RECT_F,
    rtl: bool,
    theme: Theme,
) -> Result<()> {
    let (left, right) = (r.left, r.right);
    // The lines on whole pixels, the target low enough for an overshoot.
    let half = pixel(dc) / 2.0;
    let base = r.bottom - half;
    let target = r.top + space::SCALE[1] + half;
    polyline(
        dc,
        &[Vector2 { X: left, Y: base }, Vector2 { X: right, Y: base }],
        LINE_SUBTLE.get(theme),
        0.0,
    )?;
    polyline(
        dc,
        &[
            Vector2 { X: left, Y: target },
            Vector2 {
                X: right,
                Y: target,
            },
        ],
        LINE_STRONG.get(theme),
        0.0,
    )?;
    let steps = 96;
    let points: Vec<Vector2> = (0..=steps)
        .map(|i| {
            let share = i as f32 / steps as f32;
            let x = left + share * (right - left);
            Vector2 {
                X: if rtl { left + right - x } else { x },
                Y: base - spring.progress(share * PLOT_SPAN) * (base - target),
            }
        })
        .collect();
    polyline(dc, &points, ACCENT_DEFAULT, 1.5)
}

/// A plate whose place, size and transparency change with each click.
struct Implicit {
    card: Card,
    plate: Animated,
    state: Cell<usize>,
}

impl Implicit {
    fn show(
        kit: &Kit,
        card: Card,
        brush: &windows::UI::Composition::CompositionNineGridBrush,
    ) -> Result<Self> {
        let sprite = kit.ui.compositor().CreateSpriteVisual()?;
        sprite.SetBrush(brush)?;
        let plate = card.add(&sprite.cast()?)?;
        Ok(Self {
            card,
            plate,
            state: Cell::new(0),
        })
    }

    /// Its offset, size and opacity in `state`.
    fn frame(&self, state: usize) -> (Vector3, Vector2, f32) {
        let (w, h) = self.card.size.get();
        let pad = space::CARD_PADDING;
        let (sw, sh) = (w - 2.0 * pad, (h - pad - STAGE_TOP).max(56.0));
        let (x, y, pw, ph, opacity) = match state {
            0 => (0.0, 0.0, 56.0, 56.0, 1.0),
            1 => (sw - 128.0, sh - 48.0, 128.0, 48.0, 1.0),
            _ => {
                let side = 80.0_f32.min(sh);
                ((sw - side) / 2.0, (sh - side) / 2.0, side, side, 0.4)
            }
        };
        (
            Vector3 {
                X: self.card.x(pad + x, pw),
                Y: STAGE_TOP + y,
                Z: 0.0,
            },
            Vector2 { X: pw, Y: ph },
            opacity,
        )
    }

    fn place(&self, tree: &Tree) -> Result<()> {
        if self.card.resized(tree) {
            let (offset, size, opacity) = self.frame(self.state.get());
            self.plate.offset(offset, None)?;
            self.plate.size(size, None)?;
            self.plate.opacity(opacity, None)?;
        }
        Ok(())
    }

    fn click(&self) -> Result<()> {
        let state = (self.state.get() + 1) % 3;
        self.state.set(state);
        let (offset, size, opacity) = self.frame(state);
        self.plate.offset(offset, Some(MOVE))?;
        self.plate.size(size, Some(MOVE))?;
        self.plate.opacity(opacity, Some(MOVE))
    }
}

/// Two balls set off and called back before they arrive: VANTA's keeps its
/// speed, Windows' own spring stops dead.
struct Interrupted {
    card: Card,
    ui: Rc<vanta_ui::Ui>,
    ours: Animated,
    theirs: Visual,
}

/// The top of lane `i` (0: VANTA's, 1: Windows'): its name, then its ball.
fn race_top(i: usize) -> f32 {
    STAGE_TOP + i as f32 * (CAPTION.line + space::SCALE[1] + BALL + space::SCALE[3])
}

fn ball_top(i: usize) -> f32 {
    race_top(i) + CAPTION.line + space::SCALE[1]
}

impl Interrupted {
    fn show(kit: &Kit, card: Card) -> Result<Rc<Self>> {
        let ours = card.add(&ball(kit, ACCENT_DEFAULT)?)?;
        let theirs = ball(kit, TEXT_TERTIARY.get(kit.theme))?;
        card.sprite.Children()?.InsertAtTop(&theirs)?;
        Ok(Rc::new(Self {
            card,
            ui: Rc::clone(&kit.ui),
            ours,
            theirs,
        }))
    }

    /// Where a ball is at the start or the end of its lane.
    fn x(&self, end: bool) -> f32 {
        let (w, _) = self.card.size.get();
        let pad = space::CARD_PADDING;
        self.card.x(if end { w - pad - BALL } else { pad }, BALL)
    }

    fn place(&self, tree: &Tree) -> Result<()> {
        if self.card.resized(tree) {
            let x = self.x(false);
            self.ours.offset(
                Vector3 {
                    X: x,
                    Y: ball_top(0),
                    Z: 0.0,
                },
                None,
            )?;
            self.theirs.StopAnimation(&HSTRING::from("Offset.X"))?;
            self.theirs.SetOffset(Vector3 {
                X: x,
                Y: ball_top(1),
                Z: 0.0,
            })?;
        }
        Ok(())
    }

    fn click(self: &Rc<Self>) -> Result<()> {
        self.send(true)?;
        let me = Rc::downgrade(self);
        self.ui.after(CALL_BACK, move || {
            if let Some(me) = me.upgrade() {
                let _ = me.send(false);
            }
        })
    }

    /// Both balls to the end of their lanes or back to the start.
    fn send(&self, end: bool) -> Result<()> {
        let x = self.x(end);
        self.ours.offset(
            Vector3 {
                X: x,
                Y: ball_top(0),
                Z: 0.0,
            },
            Some(MOVE),
        )?;
        let motion = &self.card.motion;
        let theirs = self.theirs.clone();
        if motion.reduced() {
            // As VANTA's: there at once, fading in.
            theirs.StopAnimation(&HSTRING::from("Offset.X"))?;
            theirs.SetOffset(Vector3 {
                X: x,
                Y: ball_top(1),
                Z: 0.0,
            })?;
            let fade = motion.keyframes(REDUCED_FADE, &[(0.0, 0.0), (1.0, 1.0)])?;
            motion.batch(
                move || theirs.StartAnimation(&HSTRING::from("Opacity"), &fade),
                || {},
            )
        } else {
            // Windows' own: a spring started on a value that moves starts
            // it from rest.
            let spring = motion.spring(MOVE, None, x)?;
            motion.batch(
                move || theirs.StartAnimation(&HSTRING::from("Offset.X"), &spring),
                || {},
            )
        }
    }
}

fn interrupted_paint(kit: &Kit) -> Paint {
    let text = Rc::clone(&kit.text);
    let (theme, rtl, para) = (kit.theme, kit.rtl(), kit.para().single_line());
    let names = [tr("VANTA's spring"), tr("Windows' own spring")];
    kit.card(
        Page::titles()[2],
        tr("Both are called back before they arrive. VANTA's keeps its speed; Windows' own stops dead."),
        move |dc, size| {
            let w = size.Width;
            let pad = space::CARD_PADDING;
            let width = w - 2.0 * pad;
            for (i, name) in names.iter().enumerate() {
                text.layout(name, Style::CAPTION, para, width)?.draw(
                    dc,
                    pad,
                    race_top(i),
                    TEXT_SECONDARY.get(theme),
                )?;
                track_plate(
                    dc,
                    mirror(rtl, w, pad, width),
                    ball_top(i) + BALL / 2.0,
                    width,
                    theme,
                )?;
            }
            Ok(())
        },
    )
}

/// Eight items that leave and come back, one after another.
struct Items {
    card: Card,
    items: Vec<Animated>,
    shown: Cell<bool>,
}

impl Items {
    fn show(
        kit: &Kit,
        card: Card,
        brush: &windows::UI::Composition::CompositionNineGridBrush,
    ) -> Result<Self> {
        let items = (0..ITEMS)
            .map(|_| {
                let sprite = kit.ui.compositor().CreateSpriteVisual()?;
                sprite.SetBrush(brush)?;
                sprite.SetSize(Vector2 {
                    X: ITEM.0,
                    Y: ITEM.1,
                })?;
                card.add(&sprite.cast()?)
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(Self {
            card,
            items,
            shown: Cell::new(true),
        })
    }

    fn home(&self, i: usize) -> Vector3 {
        let gap = space::SCALE[2];
        let (column, row) = ((i % 4) as f32, (i / 4) as f32);
        Vector3 {
            X: self
                .card
                .x(space::CARD_PADDING + column * (ITEM.0 + gap), ITEM.0),
            Y: STAGE_TOP + row * (ITEM.1 + gap),
            Z: 0.0,
        }
    }

    fn place(&self, tree: &Tree) -> Result<()> {
        if self.card.resized(tree) {
            for (i, item) in self.items.iter().enumerate() {
                item.offset(self.home(i), None)?;
            }
        }
        Ok(())
    }

    fn click(&self) -> Result<()> {
        // The direction of travel: towards the end edge.
        let ahead = if self.card.rtl { -1.0 } else { 1.0 };
        let shown = !self.shown.get();
        self.shown.set(shown);
        for (i, item) in self.items.iter().enumerate() {
            if shown {
                // Home first, wherever leaving had taken it.
                item.offset(self.home(i), None)?;
                item.enter(Vector2 { X: -ahead, Y: 0.0 }, i)?;
            } else {
                item.leave(Vector2 { X: ahead, Y: 0.0 }, i, || {})?;
            }
        }
        Ok(())
    }
}
