//! The Micro page (`02` §5): the micro-interactions of `vanta-ui::micro`,
//! one to a card, each answering its card's pointer and keys: icons that
//! morph, a go button's arrow, a refused action's shake, a recording's
//! pulse ring, hold to confirm, slide to confirm, magnetic buttons and a
//! card's glare.
//!
//! A card's still parts are drawn with it; what moves is a visual of its
//! own over it, drawn once.

use std::cell::Cell;
use std::rc::Rc;

use vanta_ui::icon::{self, Icon};
use vanta_ui::input::{Interactive, Key};
use vanta_ui::layout::{Kind, Leaf, NodeId, Props, Size, Stack, Tree};
use vanta_ui::micro::{self as fx, Glare, Hold, Magnetic, Morph, PulseRing, Slide, SlideArrow};
use vanta_ui::motion::Motion;
use vanta_ui::scene::Scene;
use vanta_ui::surface::d2d;
use vanta_ui::surface::{Paint, Surface};
use vanta_ui::text::{Style, TextAlign};
use vanta_ui::tokens::icon::BOX;
use vanta_ui::tokens::micro::{
    ARROW_STEP, HOLD, HOLD_RING, MAGNETIC, MORPH, SHAKE_CYCLES, SHAKE_DISTANCE,
};
use vanta_ui::tokens::typography::{BODY, CAPTION};
use vanta_ui::tokens::{
    radius, space, status, text_on, Color, Theme, ACCENT_DEFAULT, BG_INSET, BG_OVERLAY, DANGER,
    LINE_SUBTLE, TEXT_PRIMARY, TEXT_SECONDARY, TEXT_TERTIARY,
};
use windows::core::{Interface, Result};
use windows::Foundation::Size as WinSize;
use windows::Win32::Graphics::Direct2D::Common::D2D1_GRADIENT_STOP;
use windows::Win32::Graphics::Direct2D::{
    ID2D1DeviceContext, D2D1_EXTEND_MODE_CLAMP, D2D1_GAMMA_2_2,
    D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES, D2D1_ROUNDED_RECT,
};
use windows::UI::Composition::{ContainerVisual, SpriteVisual, Visual};
use windows_numerics::{Vector2, Vector3};

use super::{full, keep_numbers, motion, plate, rect, snap, Control, Drawn, Kit, Plates};
use crate::i18n::{tr, trf};

/// Where a card's moving parts start: under its title and two lines.
const STAGE_TOP: f32 = motion::ABOUT_TOP + 2.0 * CAPTION.line + space::CARD_GAP;
/// A button's height and an icon button's side (`02` §7's bigger size).
const BUTTON: f32 = 40.0;
/// Beside a button's text, and between its text and its icon.
const BUTTON_PADDING: f32 = space::SCALE[4];
const ICON_GAP: f32 = space::SCALE[2];
/// Between the icon buttons of a row.
const GAP: f32 = space::SCALE[3];
/// The recording dot.
const DOT: f32 = space::SCALE[3];
/// The slide's thumb, inset in its track.
const THUMB_INSET: f32 = space::SCALE[1];
const THUMB: f32 = BUTTON - 2.0 * THUMB_INSET;
/// How far out of its button the hold ring is: a gap, then the ring.
const RING_OUT: f32 = space::SCALE[0] + HOLD_RING;
/// The glare card's stage is nested in it (`02` §4).
const STAGE_RADIUS: f32 = if radius::LG > space::CARD_PADDING {
    radius::LG - space::CARD_PADDING
} else {
    0.0
};
/// The magnetic card's buttons, as on the island or the taskbar.
const MAGNETS: [Icon; 4] = [Icon::Search, Icon::Mic, Icon::Keyboard, Icon::Ellipsis];
const COLUMNS: usize = 4;

/// The cards, in the page's order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Demo {
    Morph,
    Arrow,
    Shake,
    Pulse,
    Hold,
    Slide,
    Magnetic,
    Glare,
}

const DEMOS: [Demo; 8] = [
    Demo::Morph,
    Demo::Arrow,
    Demo::Shake,
    Demo::Pulse,
    Demo::Hold,
    Demo::Slide,
    Demo::Magnetic,
    Demo::Glare,
];

fn title(d: Demo) -> &'static str {
    match d {
        Demo::Morph => tr("Icon morph"),
        Demo::Arrow => tr("Slide arrow"),
        Demo::Shake => tr("Shake"),
        Demo::Pulse => tr("Pulse ring"),
        Demo::Hold => tr("Hold to confirm"),
        Demo::Slide => tr("Slide to confirm"),
        Demo::Magnetic => tr("Magnetic"),
        Demo::Glare => tr("Glare"),
    }
}

fn about(d: Demo) -> String {
    keep_numbers(&match d {
        Demo::Morph => trf(
            "Choose the card: each icon turns into its pair in {} ms.",
            &[&(MORPH * 1000.0).round()],
        ),
        Demo::Arrow => trf(
            "Point at the card: the arrow of a go button steps {} DIP forward.",
            &[&ARROW_STEP],
        ),
        Demo::Shake => trf(
            "Choose the card: a refused action shakes {} times, {} DIP each way.",
            &[&SHAKE_CYCLES, &SHAKE_DISTANCE],
        ),
        Demo::Pulse => {
            tr("Choose the card: the recording dot sends a ring out every second.").to_owned()
        }
        Demo::Hold => trf(
            "Hold the card or Space for {} s to confirm. Less is refused.",
            &[&HOLD],
        ),
        Demo::Slide => tr("Drag across the card to the end, or use the arrow keys.").to_owned(),
        Demo::Magnetic => trf(
            "The pointer pulls island and taskbar buttons up to {} DIP.",
            &[&MAGNETIC],
        ),
        Demo::Glare => tr("A soft light follows the pointer over hero and kit cards.").to_owned(),
    })
}

/// What happened to a card.
#[derive(Clone, Copy, Debug)]
pub(super) enum Input {
    Hover(bool),
    /// The pointer over it, DIPs from its top-left corner.
    Pointer((f32, f32)),
    Press(bool),
    Invoke,
    /// It took the focus with the ring on show (`true`), or lost it.
    Focus(bool),
    DragStart,
    /// How far sideways the pointer is from where the drag started.
    Drag(f32),
    /// `true`: the drag was cancelled.
    DragEnd(bool),
    Key(Key),
}

/// What the page shows (for tests).
#[derive(Clone, Debug, PartialEq)]
pub struct State {
    /// The icons the morph card shows, or turns into.
    pub icons: Vec<Icon>,
    /// How far forward the go button's arrow is going, DIP.
    pub arrow: f32,
    /// The refused actions shown since the page was built.
    pub refused: u32,
    pub recording: bool,
    /// The hold was held long enough.
    pub held: bool,
    /// How far along its track the slide's thumb is, 0 to 1.
    pub slid: f32,
    pub slide_confirmed: bool,
    /// How far the pointer pulls each magnetic button.
    pub pulled: Vec<(f32, f32)>,
    /// The middle of the glare's light, from its card's corner.
    pub glare: (f32, f32),
}

pub(super) struct Nodes {
    cards: Vec<NodeId>,
}

/// A card: its node, its content (what moves is a child of it), what it
/// is drawn into, and its size.
struct Card {
    node: NodeId,
    sprite: SpriteVisual,
    surface: Surface,
    size: Cell<(f32, f32)>,
}

impl Card {
    fn add(&self, visual: &Visual) -> Result<()> {
        self.sprite.Children()?.InsertAtTop(visual)
    }
}

/// A magnetic button: where it is, and whether the pointer pulls it.
struct Magnet {
    holder: ContainerVisual,
    magnetic: Magnetic,
    at: Cell<(f32, f32)>,
    pulled: Cell<bool>,
}

pub(super) struct Page {
    cards: Vec<Card>,
    rtl: bool,
    scale: f32,
    motion: Rc<Motion>,
    morphs: Vec<Morph>,
    arrow: SlideArrow,
    arrow_holder: ContainerVisual,
    /// The go button's width and its text's.
    arrow_width: (f32, f32),
    /// The arrow's card is hovered, and has the focus ring.
    arrow_on: Cell<(bool, bool)>,
    shake_holder: ContainerVisual,
    shake_button: SpriteVisual,
    shake_width: f32,
    rings: PulseRing,
    recording: Rc<Cell<bool>>,
    hold: Hold,
    hold_holder: ContainerVisual,
    hold_inner: ContainerVisual,
    hold_width: f32,
    held: Rc<Cell<bool>>,
    /// The hold was confirmed during the press that is ending: its click
    /// is not a new one.
    just_held: Rc<Cell<bool>>,
    slide: Slide,
    thumb: SpriteVisual,
    slid: Rc<Cell<bool>>,
    magnets: Vec<Magnet>,
    glare: Glare,
    refused: Cell<u32>,
    _surfaces: Vec<Surface>,
}

/// The stage of a card `w` × `h`: x, y, width, height.
fn stage(w: f32, h: f32) -> (f32, f32, f32, f32) {
    let pad = space::CARD_PADDING;
    (
        pad,
        STAGE_TOP,
        (w - 2.0 * pad).max(0.0),
        (h - STAGE_TOP - pad).max(0.0),
    )
}

/// The top-left corner of something `bw` × `bh` in the middle of a
/// card's stage.
fn middle(w: f32, h: f32, bw: f32, bh: f32, scale: f32) -> (f32, f32) {
    let (sx, sy, sw, sh) = stage(w, h);
    (
        snap(sx + (sw - bw) / 2.0, scale),
        snap(sy + (sh - bh) / 2.0, scale),
    )
}

/// How many icon buttons fit beside each other on a card.
const ROW: usize = 4;

/// `n` icon buttons in the middle of a card's stage, in rows of [`ROW`]:
/// where each one is, from the start edge.
fn buttons(w: f32, h: f32, n: usize, rtl: bool, scale: f32) -> Vec<(f32, f32)> {
    let long = |n: usize| n as f32 * BUTTON + n.saturating_sub(1) as f32 * GAP;
    let high = long(n.div_ceil(ROW));
    (0..n)
        .map(|i| {
            let (row, k) = (i / ROW, i % ROW);
            let here = ROW.min(n - row * ROW);
            let (x, y) = middle(w, h, long(here), high, scale);
            let k = if rtl { here - 1 - k } else { k };
            let step = BUTTON + GAP;
            (x + k as f32 * step, y + row as f32 * step)
        })
        .collect()
}

/// The go button: its top-left corner, and where its arrow is.
fn arrow_button(
    w: f32,
    h: f32,
    (bw, tw): (f32, f32),
    rtl: bool,
    scale: f32,
) -> ((f32, f32), (f32, f32)) {
    let (bx, by) = middle(w, h, bw, BUTTON, scale);
    let ax = if rtl {
        bx + BUTTON_PADDING
    } else {
        bx + BUTTON_PADDING + tw + ICON_GAP
    };
    ((bx, by), (snap(ax, scale), by + (BUTTON - BOX) / 2.0))
}

/// The recording dot's middle, on the stage's middle line as every card's
/// control is, and the top of the text under it.
fn dot(w: f32, h: f32, scale: f32) -> ((f32, f32), f32) {
    let (x, y) = middle(w, h, DOT, DOT, scale);
    ((x + DOT / 2.0, y + DOT / 2.0), y + DOT + space::SCALE[2])
}

/// The hold ring's top-left corner (the button is `RING_OUT` in from it,
/// on the stage's middle line), and the top of the text under it.
fn hold_ring(w: f32, h: f32, bw: f32, scale: f32) -> ((f32, f32), f32) {
    let ring = (bw + 2.0 * RING_OUT, BUTTON + 2.0 * RING_OUT);
    let (x, y) = middle(w, h, ring.0, ring.1, scale);
    ((x, y), y + ring.1 + space::SCALE[2])
}

/// The slide's track: x, y, width.
fn track(w: f32, h: f32, scale: f32) -> (f32, f32, f32) {
    let (_, _, sw, _) = stage(w, h);
    let (x, y) = middle(w, h, sw, BUTTON, scale);
    (x, y, sw)
}

/// The thumb at the start of a track, and how far it travels.
fn thumb_rest(w: f32, h: f32, rtl: bool, scale: f32) -> (Vector3, f32) {
    let (x, y, tw) = track(w, h, scale);
    let start = if rtl {
        x + tw - THUMB_INSET - THUMB
    } else {
        x + THUMB_INSET
    };
    (
        Vector3 {
            X: start,
            Y: y + THUMB_INSET,
            Z: 0.0,
        },
        (tw - 2.0 * THUMB_INSET - THUMB).max(0.0),
    )
}

impl Page {
    pub(super) fn nodes(tree: &mut Tree, page: NodeId) -> Nodes {
        let mut cards = Vec::new();
        for _ in 0..DEMOS.len() / COLUMNS {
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
        DEMOS.iter().map(|&d| title(d)).collect()
    }

    pub(super) fn show(
        kit: &Kit,
        tree: &Tree,
        scene: &mut Scene,
        drawn: &mut Vec<Drawn>,
        nodes: Nodes,
        plates: &Plates,
    ) -> Result<(Self, Vec<Control>)> {
        let (theme, rtl, scale) = (kit.theme, kit.rtl(), kit.scale);
        let danger = status(DANGER, theme);
        let measure = |text: &str| -> Result<f32> {
            Ok(kit
                .text
                .measure(
                    text,
                    Style::BODY_STRONG,
                    kit.para().single_line(),
                    f32::INFINITY,
                )?
                .w
                .ceil())
        };
        let go = tr("Continue");
        let go_text = measure(go)?;
        let arrow_width = (2.0 * BUTTON_PADDING + go_text + ICON_GAP + BOX, go_text);
        let refuse = tr("Apply");
        let shake_width = 2.0 * BUTTON_PADDING + measure(refuse)?;
        let delete = tr("Delete");
        let hold_width = 2.0 * BUTTON_PADDING + measure(delete)?;
        let recording = Rc::new(Cell::new(false));
        let held = Rc::new(Cell::new(false));
        let slid = Rc::new(Cell::new(false));

        let mut controls = Vec::new();
        let mut cards = Vec::new();
        for (&node, &demo) in nodes.cards.iter().zip(&DEMOS) {
            let rest = match demo {
                Demo::Morph => morph_paint(kit),
                Demo::Arrow => arrow_paint(kit, go, arrow_width),
                Demo::Pulse => pulse_paint(kit, Rc::clone(&recording)),
                Demo::Hold => hold_paint(kit, hold_width, Rc::clone(&held)),
                Demo::Slide => slide_paint(kit, Rc::clone(&slid)),
                Demo::Glare => glare_paint(kit),
                Demo::Shake | Demo::Magnetic => nothing(),
            };
            let paint = kit.card(title(demo), &about(demo), move |dc, size| rest(dc, size));
            let (d, control) = kit.control(tree, scene, node, paint, plates)?;
            let r = tree.frame(node);
            cards.push(Card {
                node,
                sprite: d.sprite.clone(),
                surface: d.surface.clone(),
                size: Cell::new((r.w, r.h)),
            });
            drawn.push(d);
            controls.push(control);
        }
        let card = |d: Demo| &cards[DEMOS.iter().position(|&x| x == d).unwrap_or(0)];
        let mut surfaces = Vec::new();
        let c = kit.ui.compositor();
        let holder = || -> Result<ContainerVisual> { c.CreateContainerVisual() };

        // The morphs, over the plates drawn with their card.
        let mut morphs = Vec::new();
        for &pair in fx::morphs() {
            let m = Morph::new(
                &kit.ui,
                pair,
                pair.0,
                BOX,
                TEXT_PRIMARY.get(theme),
                kit.direction,
            )?;
            card(Demo::Morph).add(&m.visual().cast()?)?;
            morphs.push(m);
        }

        // The go button's arrow.
        let (surface, sprite) = piece(kit, BOX, BOX, {
            let direction = kit.direction;
            Box::new(move |dc, _| {
                icon::draw(
                    dc,
                    Icon::ArrowRight,
                    (0.0, 0.0),
                    BOX,
                    text_on(ACCENT_DEFAULT),
                    direction,
                )
            })
        })?;
        surfaces.push(surface);
        let arrow_holder = holder()?;
        arrow_holder.Children()?.InsertAtTop(&sprite)?;
        card(Demo::Arrow).add(&arrow_holder.cast()?)?;
        let arrow = SlideArrow::new(
            kit.motion(),
            &sprite.cast()?,
            Vector3::default(),
            kit.direction,
        )?;

        // The button that refuses.
        let (surface, shake_button) = piece(
            kit,
            shake_width,
            BUTTON,
            button_paint(
                kit,
                refuse,
                BG_OVERLAY.get(theme),
                Some(LINE_SUBTLE.get(theme)),
                TEXT_PRIMARY.get(theme),
            ),
        )?;
        surfaces.push(surface);
        let shake_holder = holder()?;
        shake_holder.Children()?.InsertAtTop(&shake_button)?;
        card(Demo::Shake).add(&shake_holder.cast()?)?;

        // The rings round the recording dot drawn with its card.
        let rings = PulseRing::new(&kit.ui, DOT / 2.0, danger)?;
        card(Demo::Pulse).add(&rings.visual().cast()?)?;

        // Hold to confirm: the button and its ring move together when a
        // click is refused.
        let ring_size = Vector2 {
            X: hold_width + 2.0 * RING_OUT,
            Y: BUTTON + 2.0 * RING_OUT,
        };
        let hold = Hold::new(
            &kit.ui,
            ring_size,
            radius::SM + RING_OUT,
            danger,
            kit.direction,
        )?;
        let (surface, button) = piece(
            kit,
            hold_width,
            BUTTON,
            button_paint(kit, delete, danger, None, text_on(danger)),
        )?;
        surfaces.push(surface);
        button.SetOffset(Vector3 {
            X: RING_OUT,
            Y: RING_OUT,
            Z: 0.0,
        })?;
        let hold_inner = holder()?;
        hold_inner.SetSize(ring_size)?;
        hold_inner.Children()?.InsertAtTop(&button)?;
        hold_inner.Children()?.InsertAtTop(hold.visual())?;
        let hold_holder = holder()?;
        hold_holder.Children()?.InsertAtTop(&hold_inner)?;
        card(Demo::Hold).add(&hold_holder.cast()?)?;

        // The slide's thumb, over the track drawn with its card.
        let (surface, thumb) = piece(kit, THUMB, THUMB, {
            let direction = kit.direction;
            Box::new(move |dc, size| {
                plate(dc, full(size), THUMB / 2.0, danger, None)?;
                let inset = (THUMB - BOX) / 2.0;
                icon::draw(
                    dc,
                    Icon::ArrowRight,
                    (inset, inset),
                    BOX,
                    text_on(danger),
                    direction,
                )
            })
        })?;
        surfaces.push(surface);
        let thumb_holder = holder()?;
        thumb_holder.Children()?.InsertAtTop(&thumb)?;
        card(Demo::Slide).add(&thumb_holder.cast()?)?;
        let slide = Slide::new(
            kit.motion(),
            &thumb_holder.cast()?,
            Vector3::default(),
            0.0,
            kit.direction,
        )?;

        // The magnetic buttons.
        let mut magnets = Vec::new();
        for &ic in &MAGNETS {
            let direction = kit.direction;
            let (surface, sprite) = piece(kit, BUTTON, BUTTON, {
                let (fill, line, colour) = (
                    BG_OVERLAY.get(theme),
                    LINE_SUBTLE.get(theme),
                    TEXT_PRIMARY.get(theme),
                );
                Box::new(move |dc, size| {
                    plate(dc, full(size), radius::SM, fill, Some(line))?;
                    let inset = (BUTTON - BOX) / 2.0;
                    icon::draw(dc, ic, (inset, inset), BOX, colour, direction)
                })
            })?;
            surfaces.push(surface);
            let h = holder()?;
            h.Children()?.InsertAtTop(&sprite)?;
            card(Demo::Magnetic).add(&h.cast()?)?;
            magnets.push(Magnet {
                magnetic: Magnetic::new(
                    kit.motion(),
                    &sprite.cast()?,
                    Vector3::default(),
                    Vector2 {
                        X: BUTTON,
                        Y: BUTTON,
                    },
                )?,
                holder: h,
                at: Cell::new((0.0, 0.0)),
                pulled: Cell::new(false),
            });
        }

        // The glare, over the whole of its card.
        let (gw, gh) = card(Demo::Glare).size.get();
        let glare = Glare::new(&kit.ui, Vector2 { X: gw, Y: gh }, radius::LG, scale)?;
        card(Demo::Glare).add(&glare.visual().cast()?)?;

        let page = Self {
            cards,
            rtl,
            scale,
            motion: Rc::clone(kit.motion()),
            morphs,
            arrow,
            arrow_holder,
            arrow_width,
            arrow_on: Cell::new((false, false)),
            shake_holder,
            shake_button,
            shake_width,
            rings,
            recording,
            hold,
            hold_holder,
            hold_inner,
            hold_width,
            held,
            just_held: Rc::new(Cell::new(false)),
            slide,
            thumb,
            slid,
            magnets,
            glare,
            refused: Cell::new(0),
            _surfaces: surfaces,
        };
        page.place(tree)?;
        Ok((page, controls))
    }

    pub(super) fn cards(&self) -> Vec<NodeId> {
        self.cards.iter().map(|c| c.node).collect()
    }

    fn card(&self, d: Demo) -> &Card {
        &self.cards[DEMOS.iter().position(|&x| x == d).unwrap_or(0)]
    }

    /// Takes what card `i` needs from the window's input beyond a click.
    /// The magnetic and glare cards answer the pointer alone: the keyboard
    /// passes them by.
    pub(super) fn interact(&self, i: usize, what: &mut Interactive) {
        match DEMOS.get(i) {
            Some(Demo::Slide) => what.draggable = true,
            Some(Demo::Magnetic | Demo::Glare) => {
                what.follows_pointer = true;
                what.focusable = false;
            }
            _ => {}
        }
    }

    /// Whether card `i` shrinks when pressed: only those a click does
    /// something to. The slide is dragged; the go button's arrow, the
    /// magnets and the glare answer the pointer over them.
    pub(super) fn pressable(&self, i: usize) -> bool {
        matches!(
            DEMOS.get(i),
            Some(Demo::Morph | Demo::Shake | Demo::Pulse | Demo::Hold)
        )
    }

    /// The layout changed: the moving parts go where they now belong, at
    /// once.
    pub(super) fn place(&self, tree: &Tree) -> Result<()> {
        for card in &self.cards {
            let r = tree.frame(card.node);
            card.size.set((r.w, r.h));
        }
        let (rtl, scale) = (self.rtl, self.scale);
        let at = |v: &Visual, x: f32, y: f32| v.SetOffset(Vector3 { X: x, Y: y, Z: 0.0 });

        let (w, h) = self.card(Demo::Morph).size.get();
        let places = buttons(w, h, self.morphs.len(), rtl, scale);
        let inset = (BUTTON - BOX) / 2.0;
        for (m, (x, y)) in self.morphs.iter().zip(places) {
            at(&m.visual().cast()?, x + inset, y + inset)?;
        }

        let (w, h) = self.card(Demo::Arrow).size.get();
        let (_, (ax, ay)) = arrow_button(w, h, self.arrow_width, rtl, scale);
        at(&self.arrow_holder.cast()?, ax, ay)?;

        let (w, h) = self.card(Demo::Shake).size.get();
        let (x, y) = middle(w, h, self.shake_width, BUTTON, scale);
        at(&self.shake_holder.cast()?, x, y)?;

        let (w, h) = self.card(Demo::Pulse).size.get();
        let ((cx, cy), _) = dot(w, h, scale);
        let side = self.rings.visual().Size()?.X;
        at(
            &self.rings.visual().cast()?,
            cx - side / 2.0,
            cy - side / 2.0,
        )?;

        let (w, h) = self.card(Demo::Hold).size.get();
        let ((x, y), _) = hold_ring(w, h, self.hold_width, scale);
        at(&self.hold_holder.cast()?, x, y)?;

        let (w, h) = self.card(Demo::Slide).size.get();
        let (rest, travel) = thumb_rest(w, h, rtl, scale);
        self.slide.set_track(rest, travel)?;

        let (w, h) = self.card(Demo::Magnetic).size.get();
        let places = buttons(w, h, self.magnets.len(), rtl, scale);
        for (m, (x, y)) in self.magnets.iter().zip(places) {
            at(&m.holder.cast()?, x, y)?;
            m.at.set((x, y));
        }

        let (w, h) = self.card(Demo::Glare).size.get();
        self.glare.set_size(Vector2 { X: w, Y: h })
    }

    /// Card `i` was told `input`.
    pub(super) fn input(&self, i: usize, input: Input) -> Result<()> {
        let Some(&demo) = DEMOS.get(i) else {
            return Ok(());
        };
        match (demo, input) {
            (Demo::Morph, Input::Invoke) => {
                for m in &self.morphs {
                    m.toggle()?;
                }
            }
            (Demo::Arrow, Input::Hover(on)) => self.arrow(Some(on), None)?,
            (Demo::Arrow, Input::Focus(on)) => self.arrow(None, Some(on))?,
            (Demo::Shake, Input::Invoke) => self.refuse(&self.shake_button.cast()?)?,
            (Demo::Pulse, Input::Invoke) => {
                let on = !self.recording.get();
                self.recording.set(on);
                if on {
                    self.rings.start()?;
                } else {
                    self.rings.stop()?;
                }
                self.card(Demo::Pulse).surface.paint()?;
            }
            (Demo::Hold, Input::Press(on)) => {
                if on {
                    self.just_held.set(false);
                }
                let (held, just) = (Rc::clone(&self.held), Rc::clone(&self.just_held));
                let surface = self.card(Demo::Hold).surface.clone();
                self.hold.press(on, move || {
                    held.set(true);
                    just.set(true);
                    let _ = surface.paint();
                })?;
            }
            (Demo::Hold, Input::Invoke) => {
                if self.just_held.replace(false) {
                    // The click that ends the hold that confirmed.
                } else if self.held.get() {
                    self.hold.reset()?;
                    self.held.set(false);
                    self.card(Demo::Hold).surface.paint()?;
                } else {
                    self.refuse(&self.hold_inner.cast()?)?;
                }
            }
            (Demo::Slide, Input::DragStart) => self.slide.grab(),
            (Demo::Slide, Input::Drag(dx)) => {
                self.slide.drag(dx)?;
            }
            (Demo::Slide, Input::DragEnd(cancelled)) => {
                if cancelled {
                    if !self.slide.confirmed() {
                        self.slide.reset()?;
                    }
                } else if self.slide.release()? {
                    self.slid_now()?;
                }
            }
            (Demo::Slide, Input::Key(key)) if key == Key::LEFT || key == Key::RIGHT => {
                let forward = (key == Key::RIGHT) != self.rtl;
                if self.slide.step(forward)? {
                    self.slid_now()?;
                }
            }
            (Demo::Slide, Input::Invoke) => {
                if self.slid.get() {
                    self.slide.reset()?;
                    self.slid.set(false);
                    self.card(Demo::Slide).surface.paint()?;
                } else {
                    self.refuse(&self.thumb.cast()?)?;
                }
            }
            (Demo::Magnetic, Input::Pointer((px, py))) => {
                for m in &self.magnets {
                    let (x, y) = m.at.get();
                    let over = px >= x && px < x + BUTTON && py >= y && py < y + BUTTON;
                    if over {
                        m.magnetic.pull((px - x, py - y))?;
                        m.pulled.set(true);
                    } else if m.pulled.replace(false) {
                        m.magnetic.release()?;
                    }
                }
            }
            (Demo::Magnetic, Input::Hover(false)) => {
                for m in &self.magnets {
                    if m.pulled.replace(false) {
                        m.magnetic.release()?;
                    }
                }
            }
            (Demo::Glare, Input::Hover(on)) => self.glare.hover(on)?,
            (Demo::Glare, Input::Pointer(p)) => self.glare.follow(p)?,
            _ => {}
        }
        Ok(())
    }

    /// The go button's arrow: forward while its card is hovered or has
    /// the focus ring.
    fn arrow(&self, hovered: Option<bool>, focused: Option<bool>) -> Result<()> {
        let (h, f) = self.arrow_on.get();
        let now = (hovered.unwrap_or(h), focused.unwrap_or(f));
        self.arrow_on.set(now);
        if (now.0 || now.1) != (h || f) {
            self.arrow.hover(now.0 || now.1)?;
        }
        Ok(())
    }

    /// The slide reached the end of its track.
    fn slid_now(&self) -> Result<()> {
        if !self.slid.replace(true) {
            self.card(Demo::Slide).surface.paint()?;
        }
        Ok(())
    }

    /// A refused action: `visual` shakes.
    fn refuse(&self, visual: &Visual) -> Result<()> {
        self.refused.set(self.refused.get() + 1);
        fx::shake(&self.motion, visual)
    }

    /// The magnetic card's node, and its buttons from its corner, the
    /// start one first: x, y, side.
    pub(super) fn magnets(&self) -> (NodeId, Vec<(f32, f32, f32)>) {
        let node = self.card(Demo::Magnetic).node;
        let at = self.magnets.iter().map(|m| {
            let (x, y) = m.at.get();
            (x, y, BUTTON)
        });
        (node, at.collect())
    }

    pub(super) fn state(&self) -> Result<State> {
        Ok(State {
            icons: self.morphs.iter().map(Morph::shown).collect(),
            arrow: self.arrow.step(),
            refused: self.refused.get(),
            recording: self.recording.get(),
            held: self.held.get(),
            slid: self.slide.progress(),
            slide_confirmed: self.slid.get(),
            pulled: self
                .magnets
                .iter()
                .map(|m| {
                    let p = m.magnetic.pulled();
                    (p.X, p.Y)
                })
                .collect(),
            glare: self.glare.centre()?,
        })
    }
}

/// A part of a card that moves, drawn once into a surface of its own.
fn piece(kit: &Kit, w: f32, h: f32, paint: Paint) -> Result<(Surface, SpriteVisual)> {
    let surface = kit.ui.surfaces().create(
        WinSize {
            Width: w,
            Height: h,
        },
        kit.scale,
        paint,
    )?;
    let sprite = kit.ui.compositor().CreateSpriteVisual()?;
    sprite.SetBrush(surface.brush())?;
    sprite.SetSize(Vector2 { X: w, Y: h })?;
    Ok((surface, sprite))
}

/// A button: `fill`, edged with `line`, its `text` in the middle.
fn button_paint(kit: &Kit, text: &str, fill: Color, line: Option<Color>, colour: Color) -> Paint {
    let fonts = Rc::clone(&kit.text);
    let text = text.to_owned();
    let para = kit.para().single_line().align(TextAlign::Center);
    Box::new(move |dc, size| {
        plate(dc, full(size), radius::SM, fill, line)?;
        fonts
            .layout(&text, Style::BODY_STRONG, para, size.Width)?
            .draw(dc, 0.0, (size.Height - BODY.line) / 2.0, colour)
    })
}

/// What a card's stage draws: `(dc, its size)`.
type Rest = Box<dyn Fn(&ID2D1DeviceContext, WinSize) -> Result<()>>;

/// Nothing more: what the card shows moves.
fn nothing() -> Rest {
    Box::new(|_: &ID2D1DeviceContext, _: WinSize| Ok(()))
}

/// The plates under the morphing icons.
fn morph_paint(kit: &Kit) -> Rest {
    let (theme, rtl, scale) = (kit.theme, kit.rtl(), kit.scale);
    Box::new(move |dc, size| {
        for (x, y) in buttons(size.Width, size.Height, fx::morphs().len(), rtl, scale) {
            plate(
                dc,
                rect(x, y, BUTTON, BUTTON),
                radius::SM,
                BG_OVERLAY.get(theme),
                Some(LINE_SUBTLE.get(theme)),
            )?;
        }
        Ok(())
    })
}

/// The go button, its arrow left to the visual over it.
fn arrow_paint(kit: &Kit, text: &'static str, width: (f32, f32)) -> Rest {
    let fonts = Rc::clone(&kit.text);
    let (rtl, scale) = (kit.rtl(), kit.scale);
    let para = kit.para().single_line();
    Box::new(move |dc, size| {
        let ((bx, by), _) = arrow_button(size.Width, size.Height, width, rtl, scale);
        plate(
            dc,
            rect(bx, by, width.0, BUTTON),
            radius::SM,
            ACCENT_DEFAULT,
            None,
        )?;
        let tx = if rtl {
            bx + BUTTON_PADDING + BOX + ICON_GAP
        } else {
            bx + BUTTON_PADDING
        };
        fonts.layout(text, Style::BODY_STRONG, para, width.1)?.draw(
            dc,
            tx,
            by + (BUTTON - BODY.line) / 2.0,
            text_on(ACCENT_DEFAULT),
        )
    })
}

/// The recording dot, red while recording, and what it is doing.
fn pulse_paint(kit: &Kit, recording: Rc<Cell<bool>>) -> Rest {
    let fonts = Rc::clone(&kit.text);
    let (theme, scale) = (kit.theme, kit.scale);
    let para = kit.para().single_line().align(TextAlign::Center);
    Box::new(move |dc, size| {
        let on = recording.get();
        let ((cx, cy), top) = dot(size.Width, size.Height, scale);
        let colour = if on {
            status(DANGER, theme)
        } else {
            TEXT_TERTIARY.get(theme)
        };
        plate(
            dc,
            rect(cx - DOT / 2.0, cy - DOT / 2.0, DOT, DOT),
            DOT / 2.0,
            colour,
            None,
        )?;
        let (sx, _, sw, _) = stage(size.Width, size.Height);
        let text = if on {
            tr("Now recording")
        } else {
            tr("Not recording")
        };
        fonts
            .layout(text, Style::CAPTION, para, sw)?
            .draw(dc, sx, top, TEXT_SECONDARY.get(theme))
    })
}

/// Under the hold button, once it is confirmed, that it is.
fn hold_paint(kit: &Kit, width: f32, held: Rc<Cell<bool>>) -> Rest {
    let fonts = Rc::clone(&kit.text);
    let (theme, scale) = (kit.theme, kit.scale);
    let para = kit.para().single_line().align(TextAlign::Center);
    Box::new(move |dc, size| {
        if !held.get() {
            return Ok(());
        }
        let (_, top) = hold_ring(size.Width, size.Height, width, scale);
        let (sx, _, sw, _) = stage(size.Width, size.Height);
        fonts
            .layout(tr("Confirmed"), Style::CAPTION, para, sw)?
            .draw(dc, sx, top, TEXT_SECONDARY.get(theme))
    })
}

/// The slide's track and what it says: what to do, or that it is done.
fn slide_paint(kit: &Kit, slid: Rc<Cell<bool>>) -> Rest {
    let fonts = Rc::clone(&kit.text);
    let (theme, rtl, scale) = (kit.theme, kit.rtl(), kit.scale);
    let para = kit.para().single_line().align(TextAlign::Center);
    Box::new(move |dc, size| {
        let (x, y, w) = track(size.Width, size.Height, scale);
        plate(
            dc,
            rect(x, y, w, BUTTON),
            BUTTON / 2.0,
            BG_INSET.get(theme),
            Some(LINE_SUBTLE.get(theme)),
        )?;
        let done = slid.get();
        // The words keep clear of the thumb: after it at the start, before
        // it at the end.
        let thumb = THUMB_INSET + THUMB + ICON_GAP;
        let (from_start, from_end) = if done {
            (BUTTON_PADDING, thumb)
        } else {
            (thumb, BUTTON_PADDING)
        };
        let width = (w - from_start - from_end).max(0.0);
        let left = if rtl { x + from_end } else { x + from_start };
        let text = if done {
            tr("Confirmed")
        } else {
            tr("Slide to reset")
        };
        fonts.layout(text, Style::BODY_STRONG, para, width)?.draw(
            dc,
            left,
            y + (BUTTON - BODY.line) / 2.0,
            TEXT_SECONDARY.get(theme),
        )
    })
}

/// The stage the glare falls on, a hero stage: one sweep from the accent
/// at its top start corner into the dark (`02` §1 allows a gradient there
/// alone; the app icon's field is the same violet to near black). It is so
/// in both themes, as a kit's preview or a hero tile's picture would be: a
/// white light shows on nothing lighter.
fn glare_paint(kit: &Kit) -> Rest {
    let rtl = kit.rtl();
    Box::new(move |dc, size| {
        let (x, y, w, h) = stage(size.Width, size.Height);
        let stops = [
            D2D1_GRADIENT_STOP {
                position: 0.0,
                color: d2d(ACCENT_DEFAULT),
            },
            D2D1_GRADIENT_STOP {
                position: 1.0,
                color: d2d(BG_INSET.get(Theme::Dark)),
            },
        ];
        let (from, to) = if rtl { (x + w, x) } else { (x, x + w) };
        // SAFETY: drawing calls on a context between BeginDraw and EndDraw.
        unsafe {
            // The render target's: gamma 2.2 stops, as the surfaces'
            // colours are.
            let collection = (**dc).CreateGradientStopCollection(
                &stops,
                D2D1_GAMMA_2_2,
                D2D1_EXTEND_MODE_CLAMP,
            )?;
            let brush = dc.CreateLinearGradientBrush(
                &D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                    startPoint: Vector2 { X: from, Y: y },
                    endPoint: Vector2 { X: to, Y: y + h },
                },
                None,
                &collection,
            )?;
            dc.FillRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: rect(x, y, w, h),
                    radiusX: STAGE_RADIUS,
                    radiusY: STAGE_RADIUS,
                },
                &brush,
            );
        }
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_stage_holds_what_it_shows() {
        // The default card: a quarter of the page's width less the gaps.
        let (w, h) = (252.0, 260.0);
        let (sx, sy, sw, sh) = stage(w, h);
        for n in [4, fx::morphs().len()] {
            let all = buttons(w, h, n, false, 1.0);
            for &(x, y) in &all {
                assert!(x >= sx && x + BUTTON <= sx + sw, "{n}: {all:?}");
                assert!(y >= sy && y + BUTTON <= sy + sh, "{n}: {all:?}");
            }
            let rtl = buttons(w, h, n, true, 1.0);
            assert_eq!(rtl[0], all[3], "right to left, the first goes last");
        }
        let (rest, travel) = thumb_rest(w, h, false, 1.0);
        let (tx, _, tw) = track(w, h, 1.0);
        assert_eq!(rest.X, tx + THUMB_INSET);
        assert_eq!(rest.X + travel + THUMB + THUMB_INSET, tx + tw);
        let (back, _) = thumb_rest(w, h, true, 1.0);
        assert_eq!(
            back.X,
            rest.X + travel,
            "right to left it starts at the right"
        );
        // Every card's control sits on its stage's middle line: the dot
        // and the hold button as the buttons do.
        let line = middle(w, h, BUTTON, BUTTON, 1.0).1 + BUTTON / 2.0;
        assert_eq!(dot(w, h, 1.0).0 .1, line);
        let ((_, ring_y), _) = hold_ring(w, h, 80.0, 1.0);
        assert_eq!(ring_y + RING_OUT + BUTTON / 2.0, line);
        assert_eq!(snap(10.3, 1.5), 15.0 / 1.5);
    }

    /// The pulse card says "every second".
    #[test]
    fn the_pulse_card_says_what_the_ring_does() {
        assert_eq!(vanta_ui::tokens::micro::PULSE_EVERY, 1.0);
    }
}
