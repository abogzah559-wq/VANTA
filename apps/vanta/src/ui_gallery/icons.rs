//! The Icons page (`02` §6): the Lucide icons VANTA carries, each drawn
//! with Direct2D from one geometry made once: the set by name, four sizes
//! with the same 1.5 DIP stroke, the colours an icon takes, and mirroring,
//! where right to left the arrows turn round and play and search do not.
//! Nothing on it moves or takes input. Icons start on whole pixels, so no
//! stroke is smeared over two.

use std::rc::Rc;

use vanta_ui::icon::{self, Icon};
use vanta_ui::layout::{Direction, Kind, Leaf, NodeId, Props, Size, Stack, Tree};
use vanta_ui::scene::Scene;
use vanta_ui::surface::Paint;
use vanta_ui::text::{Style, TextAlign};
use vanta_ui::tokens::icon::{BOX, STROKE};
use vanta_ui::tokens::typography::{BODY, CAPTION};
use vanta_ui::tokens::{
    radius, space, status, Color, ACCENT_DEFAULT, BG_RAISED, DANGER, INFO, LINE_SUBTLE, OK,
    TEXT_PRIMARY, TEXT_SECONDARY, TEXT_TERTIARY, WARN,
};
use windows::core::Result;
use windows::Win32::Graphics::Direct2D::ID2D1DeviceContext;

use super::{full, keep_numbers, motion, plate, snap, Drawn, Kit};
use crate::i18n::{tr, trf};

/// The set: four names to a row.
const COLUMNS: usize = 4;
const ROW: f32 = 32.0;
/// Between an icon and its name.
const NAME_GAP: f32 = space::SCALE[3];
/// Where the set starts: under the card's title and one line.
const SET_TOP: f32 = motion::ABOUT_TOP + CAPTION.line + space::CARD_GAP;
/// Where the other cards' icons start: under the title and two lines.
const STAGE_TOP: f32 = motion::ABOUT_TOP + 2.0 * CAPTION.line + space::CARD_GAP;
/// The sizes shown, DIP: `02` §6's box among them.
const SIZES: [f32; 4] = [16.0, BOX, 24.0, 32.0];
const SIZED: [Icon; 2] = [Icon::Search, Icon::Mic];
/// The colours shown, four to a row.
const PER_ROW: usize = 4;
/// The icons drawn both ways: three that point a way, two that do not.
const BOTH_WAYS: [Icon; 5] = [
    Icon::ArrowRight,
    Icon::ChevronLeft,
    Icon::ChevronRight,
    Icon::Play,
    Icon::Search,
];

pub(super) struct Nodes {
    set: NodeId,
    sizes: NodeId,
    colours: NodeId,
    mirrored: NodeId,
}

pub(super) struct Page {
    cards: [NodeId; 4],
}

/// The rows the set takes.
fn rows() -> usize {
    Icon::ALL.len().div_ceil(COLUMNS)
}

/// How high the cards under the set are: what the tallest of them holds
/// (two rows of colours, each an icon over its name) and its padding.
fn stage_height() -> f32 {
    let sizes = 2.0 * SIZES[SIZES.len() - 1] + space::SCALE[2] + space::SCALE[3] + CAPTION.line;
    let colours =
        (ROW - BOX) / 2.0 + 2.0 * (BOX + space::SCALE[1] + CAPTION.line) + space::SCALE[3];
    let mirrored = 2.0 * ROW + space::SCALE[2];
    STAGE_TOP + sizes.max(colours).max(mirrored) + space::CARD_PADDING
}

impl Page {
    /// The page's cards in `content`, which scrolls: the set has grown past
    /// what the window holds with the cards under it.
    pub(super) fn nodes(tree: &mut Tree, content: NodeId) -> Nodes {
        let height = SET_TOP + rows() as f32 * ROW + space::CARD_PADDING;
        let set = tree.add(
            Kind::Leaf(Leaf::Fixed(Size::new(0.0, height))),
            Props::default(),
        );
        let row = tree.add(
            Kind::Stack(Stack::row().gap(space::CARD_GAP)),
            Props::default(),
        );
        let mut card = || {
            let node = tree.add(
                Kind::Leaf(Leaf::Fixed(Size::new(0.0, stage_height()))),
                Props::flex(1.0),
            );
            tree.append(row, node);
            node
        };
        let (sizes, colours, mirrored) = (card(), card(), card());
        tree.append(content, set);
        tree.append(content, row);
        Nodes {
            set,
            sizes,
            colours,
            mirrored,
        }
    }

    pub(super) fn show(
        kit: &Kit,
        tree: &Tree,
        scene: &mut Scene,
        drawn: &mut Vec<Drawn>,
        nodes: Nodes,
    ) -> Result<Self> {
        let cards = [nodes.set, nodes.sizes, nodes.colours, nodes.mirrored];
        let paints = [
            set_paint(kit),
            sizes_paint(kit),
            colours_paint(kit),
            mirrored_paint(kit),
        ];
        for (node, paint) in cards.into_iter().zip(paints) {
            drawn.push(kit.draw(tree, scene, node, paint)?);
        }
        Ok(Self { cards })
    }

    pub(super) fn cards(&self) -> Vec<NodeId> {
        self.cards.to_vec()
    }
}

/// A card that takes no input: its plate, title and description; `rest`
/// draws what else it shows in a card `w` × `h`.
fn card(
    kit: &Kit,
    title: &str,
    about: &str,
    rest: impl Fn(&ID2D1DeviceContext, f32, f32) -> Result<()> + 'static,
) -> Paint {
    let theme = kit.theme;
    let text = kit.card(title, about, move |dc, size| {
        rest(dc, size.Width, size.Height)
    });
    Box::new(move |dc, size| {
        plate(
            dc,
            full(size),
            radius::LG,
            BG_RAISED.get(theme),
            Some(LINE_SUBTLE.get(theme)),
        )?;
        text(dc, size)
    })
}

/// x of something `w` wide that is `x` from the start edge of a card
/// `card` wide.
fn mirror(rtl: bool, card: f32, x: f32, w: f32) -> f32 {
    if rtl {
        card - x - w
    } else {
        x
    }
}

/// The middles of `cells` columns across a card `w` wide, from its start
/// edge.
fn middles(rtl: bool, w: f32, cells: usize) -> Vec<f32> {
    let pad = space::CARD_PADDING;
    let cell = (w - 2.0 * pad) / cells as f32;
    (0..cells)
        .map(|i| {
            let x = pad + (i as f32 + 0.5) * cell;
            if rtl {
                w - x
            } else {
                x
            }
        })
        .collect()
}

/// The set: every icon as it is drawn left to right, beside its name
/// (Lucide's, as the code knows it); the Mirroring card shows which turn
/// round.
fn set_paint(kit: &Kit) -> Paint {
    let fonts = Rc::clone(&kit.text);
    let (para, theme, rtl, scale) = (kit.para().single_line(), kit.theme, kit.rtl(), kit.scale);
    card(
        kit,
        tr("The set"),
        &keep_numbers(&crate::i18n::trn(
            "{} Lucide icons, each drawn from one geometry made once.",
            Icon::ALL.len() as u64,
            &[&Icon::ALL.len()],
        )),
        move |dc, w, _| {
            let pad = space::CARD_PADDING;
            let cell = (w - 2.0 * pad) / COLUMNS as f32;
            let name_width = (cell - BOX - NAME_GAP - space::SCALE[4]).max(0.0);
            for (i, &ic) in Icon::ALL.iter().enumerate() {
                let (column, row) = (i % COLUMNS, i / COLUMNS);
                let x = pad + column as f32 * cell;
                let y = SET_TOP + row as f32 * ROW;
                icon::draw(
                    dc,
                    ic,
                    (
                        snap(mirror(rtl, w, x, BOX), scale),
                        snap(y + (ROW - BOX) / 2.0, scale),
                    ),
                    BOX,
                    TEXT_PRIMARY.get(theme),
                    Direction::Ltr,
                )?;
                fonts
                    .layout(ic.name(), Style::BODY, para, name_width)?
                    .draw(
                        dc,
                        mirror(rtl, w, x + BOX + NAME_GAP, name_width),
                        y + (ROW - BODY.line) / 2.0,
                        TEXT_SECONDARY.get(theme),
                    )?;
            }
            Ok(())
        },
    )
}

/// Four sizes, the stroke 1.5 DIP at each.
fn sizes_paint(kit: &Kit) -> Paint {
    let fonts = Rc::clone(&kit.text);
    let (theme, direction, rtl, scale) = (kit.theme, kit.direction, kit.rtl(), kit.scale);
    let para = kit.para().single_line().align(TextAlign::Center);
    let names: Vec<String> = SIZES
        .iter()
        .map(|&s| keep_numbers(&trf("{} DIP", &[&s])))
        .collect();
    // Two sentences, a line each.
    let about = format!(
        "{}\n{}",
        keep_numbers(&trf("The stroke stays {} DIP at every size.", &[&STROKE])),
        keep_numbers(&trf("{} DIP is the box.", &[&BOX])),
    );
    card(kit, tr("Sizes"), &about, move |dc, w, _| {
        let biggest = SIZES[SIZES.len() - 1];
        let middles = middles(rtl, w, SIZES.len());
        let cell = (w - 2.0 * space::CARD_PADDING) / SIZES.len() as f32;
        for (row, &ic) in SIZED.iter().enumerate() {
            let top = STAGE_TOP + row as f32 * (biggest + space::SCALE[2]);
            for (&size, &middle) in SIZES.iter().zip(&middles) {
                icon::draw(
                    dc,
                    ic,
                    (
                        snap(middle - size / 2.0, scale),
                        snap(top + (biggest - size) / 2.0, scale),
                    ),
                    size,
                    TEXT_PRIMARY.get(theme),
                    direction,
                )?;
            }
        }
        let top = STAGE_TOP
            + SIZED.len() as f32 * biggest
            + (SIZED.len() - 1) as f32 * space::SCALE[2]
            + space::SCALE[3];
        for (name, &middle) in names.iter().zip(&middles) {
            fonts.layout(name, Style::CAPTION, para, cell)?.draw(
                dc,
                middle - cell / 2.0,
                top,
                TEXT_SECONDARY.get(theme),
            )?;
        }
        Ok(())
    })
}

/// The colours an icon takes: text's three, the accent, and the status
/// colours, each with its own icon.
fn colours_paint(kit: &Kit) -> Paint {
    let fonts = Rc::clone(&kit.text);
    let (theme, direction, rtl, scale) = (kit.theme, kit.direction, kit.rtl(), kit.scale);
    let para = kit.para().single_line().align(TextAlign::Center);
    let swatches: [(Icon, Color, &'static str); 8] = [
        (Icon::Search, TEXT_PRIMARY.get(theme), tr("Primary")),
        (Icon::Search, TEXT_SECONDARY.get(theme), tr("Secondary")),
        (Icon::Search, TEXT_TERTIARY.get(theme), tr("Disabled")),
        (Icon::Search, ACCENT_DEFAULT, tr("Accent")),
        (Icon::CircleCheck, status(OK, theme), tr("Success")),
        (
            Icon::TriangleExclamationPoint,
            status(WARN, theme),
            tr("Warning"),
        ),
        (
            Icon::CircleExclamationPoint,
            status(DANGER, theme),
            tr("Danger"),
        ),
        (Icon::Info, status(INFO, theme), tr("Info")),
    ];
    card(
        kit,
        tr("Colours"),
        tr("The text colours, the accent, and each status colour with its icon."),
        move |dc, w, _| {
            let middles = middles(rtl, w, PER_ROW);
            let cell = (w - 2.0 * space::CARD_PADDING) / PER_ROW as f32;
            let row_height = BOX + space::SCALE[1] + CAPTION.line;
            for (i, &(ic, colour, name)) in swatches.iter().enumerate() {
                let middle = middles[i % PER_ROW];
                // The first row's icons on the line of the other cards'
                // first rows: in the middle of a row `ROW` high.
                let top = STAGE_TOP
                    + (ROW - BOX) / 2.0
                    + (i / PER_ROW) as f32 * (row_height + space::SCALE[3]);
                icon::draw(
                    dc,
                    ic,
                    (snap(middle - BOX / 2.0, scale), snap(top, scale)),
                    BOX,
                    colour,
                    direction,
                )?;
                fonts.layout(name, Style::CAPTION, para, cell)?.draw(
                    dc,
                    middle - cell / 2.0,
                    top + BOX + space::SCALE[1],
                    TEXT_SECONDARY.get(theme),
                )?;
            }
            Ok(())
        },
    )
}

/// Each icon drawn left to right and right to left: the arrows turn round,
/// play and search do not.
fn mirrored_paint(kit: &Kit) -> Paint {
    let fonts = Rc::clone(&kit.text);
    let (theme, rtl, scale) = (kit.theme, kit.rtl(), kit.scale);
    let para = kit.para().single_line();
    let rows = [
        (Direction::Ltr, tr("Left to right")),
        (Direction::Rtl, tr("Right to left")),
    ];
    card(
        kit,
        tr("Mirroring"),
        tr("Arrows turn round right to left; play and search stay as they are."),
        move |dc, w, _| {
            let pad = space::CARD_PADDING;
            // The rows' names as wide as the wider needs; the icons in even
            // steps that end on the card's end edge.
            let mut label = 0.0_f32;
            for &(_, name) in &rows {
                let size = fonts.measure(name, Style::CAPTION, para, f32::INFINITY)?;
                label = label.max(size.w.ceil());
            }
            let n = BOTH_WAYS.len();
            let room = w - 2.0 * pad - label - space::CARD_GAP;
            let step = (room / n as f32).clamp(BOX + space::SCALE[2], ROW + space::SCALE[2]);
            for (r, &(direction, name)) in rows.iter().enumerate() {
                let top = STAGE_TOP + r as f32 * (ROW + space::SCALE[2]);
                fonts.layout(name, Style::CAPTION, para, label)?.draw(
                    dc,
                    mirror(rtl, w, pad, label),
                    top + (ROW - CAPTION.line) / 2.0,
                    TEXT_SECONDARY.get(theme),
                )?;
                for (i, &ic) in BOTH_WAYS.iter().enumerate() {
                    let x = w - pad - (n - i) as f32 * step + (step - BOX);
                    icon::draw(
                        dc,
                        ic,
                        (
                            snap(mirror(rtl, w, x, BOX), scale),
                            snap(top + (ROW - BOX) / 2.0, scale),
                        ),
                        BOX,
                        TEXT_PRIMARY.get(theme),
                        direction,
                    )?;
                }
            }
            Ok(())
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_set_fits_its_rows() {
        assert!(rows() * COLUMNS >= Icon::ALL.len());
        assert!((rows() - 1) * COLUMNS < Icon::ALL.len());
        assert!(SIZES.contains(&BOX));
    }

    #[test]
    fn numbers_keep_their_units() {
        assert_eq!(
            keep_numbers("shakes 3 times, 6 DIP"),
            "shakes 3\u{a0}times, 6\u{a0}DIP"
        );
        assert_eq!(keep_numbers("كل 3 مرات"), "كل 3\u{a0}مرات");
        assert_eq!(keep_numbers("no number here"), "no number here");
        assert_eq!(snap(10.3, 1.5), 15.0 / 1.5);
    }
}
