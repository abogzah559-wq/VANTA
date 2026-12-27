//! The Colours page (F1.9): a row of colours in every state, the accent
//! colours to choose from, and a colour picker that follows them; and a
//! picture with the point of it that stays in view (`07` P9).

use std::cell::RefCell;
use std::rc::Rc;

use vanta_ui::layout::{NodeId, Size};
use vanta_ui::tokens::{space, Color, ACCENT_PRESETS};
use vanta_ui::widgets::colour::{ColorPicker, ColorSwatchRow, PickerWords};
use vanta_ui::widgets::focal::FocalPoint;
use vanta_ui::widgets::picture::Pixels;
use vanta_ui::widgets::Widget;
use windows::core::Result;

use super::{held, pile, side_by_side, Builder, Pinner, State};
use crate::home::theme_crop::point_says;
use crate::i18n::{tr, trf};

/// The accent colours' names, in `ACCENT_PRESETS`' order.
fn names() -> [&'static str; 7] {
    [
        tr("Violet"),
        tr("Blue"),
        tr("Teal"),
        tr("Green"),
        tr("Amber"),
        tr("Orange"),
        tr("Pink"),
    ]
}

/// The accent colours with their names.
fn accents() -> Vec<(Color, &'static str)> {
    ACCENT_PRESETS.iter().copied().zip(names()).collect()
}

/// The table's row: four colours, none chosen, so that each state shows
/// on the first one without the chosen one's ring.
fn row_of(b: &mut Builder, _: usize, state: State) -> Result<(Rc<dyn Widget>, Option<Pinner>)> {
    let row = ColorSwatchRow::new(b.cx, b.tree, tr("Accent colour"), &accents()[..4], None)?;
    row.set_enabled(state.enabled())?;
    held(row)
}

/// The picture with a point, DIPs.
const PICTURE: Size = Size { w: 288.0, h: 162.0 };

/// A sun over a dark hill, drawn dot by dot.
fn picture() -> Pixels {
    let (width, height) = (PICTURE.w as u32 * 2, PICTURE.h as u32 * 2);
    let sky = |c: Color, k: f32| [c.b, c.g, c.r].map(|v| (v * k * 255.0).round() as u8);
    let mut bgra = Vec::new();
    for y in 0..height {
        for x in 0..width {
            let (x, y) = (x as f32 / width as f32, y as f32 / height as f32);
            // The picture is 16 by 9.
            let sun = ((x - 0.7).powi(2) + ((y - 0.4) * 9.0 / 16.0).powi(2)).sqrt();
            let [b, g, r] = if y > 0.72 + 0.12 * (x * 5.0).sin() {
                sky(ACCENT_PRESETS[0], 0.12)
            } else if sun < 0.07 {
                sky(ACCENT_PRESETS[4], 1.0)
            } else {
                sky(ACCENT_PRESETS[0], 0.9 - 0.6 * y)
            };
            bgra.extend([b, g, r, 255]);
        }
    }
    Pixels {
        width,
        height,
        bgra,
    }
}

pub(super) fn colours(b: &mut Builder, page: NodeId) -> Result<()> {
    let row = side_by_side(b, page);
    // Each card says one line, so that what they hold starts level.
    let states = b.card(
        row,
        tr("States"),
        Some(tr("Each row is one state; no colour is chosen yet.")),
        0.0,
    )?;
    b.table_of(states, &[], &[""], &State::ALL, None, row_of)?;

    let middle = pile(b, row, 1.0);
    let accent = b.card(
        middle,
        tr("Accent colour"),
        Some(tr("Choose with the pointer, the arrow keys, Home or End.")),
        0.0,
    )?;
    let swatches = ColorSwatchRow::new(b.cx, b.tree, tr("Accent colour"), &accents(), Some(0))?;
    let picker = ColorPicker::new(
        b.cx,
        b.tree,
        &PickerWords {
            name: tr("Colour picker"),
            square: tr("Saturation and brightness"),
            hue: tr("Hue"),
            hex: tr("Hex value"),
            hex_hint: tr("#RRGGBB"),
            eyedropper: tr("Pick a colour from the screen"),
            not_a_colour: tr("Write the colour as six hex digits, for example #7C6CFF."),
        },
        ACCENT_PRESETS[0],
    )?
    .square_value(|s, v| {
        trf(
            "Saturation {} %, brightness {} %",
            &[&(s * 100.0).round(), &(v * 100.0).round()],
        )
    })
    .hue_value(|h| trf("{} degrees", &[&h.round()]));

    // The picker shows the colour chosen in the row; a colour of the
    // picker's own chooses the swatch it matches, or none.
    let to_picker = Rc::new(RefCell::new(Some(picker.clone())));
    let to_row = Rc::new(RefCell::new(Some(swatches.clone())));
    let p = Rc::clone(&to_picker);
    swatches.on_change(move |i| {
        if let Some(picker) = p.borrow().clone() {
            let _ = picker.set_colour(ACCENT_PRESETS[i]);
        }
    });
    let r = Rc::clone(&to_row);
    picker.on_change(move |c| {
        if let Some(row) = r.borrow().clone() {
            let same = |a: Color| {
                [(a.r, c.r), (a.g, c.g), (a.b, c.b)]
                    .iter()
                    .all(|(x, y)| (x - y).abs() < 0.5 / 255.0)
            };
            let _ = row.select(ACCENT_PRESETS.iter().position(|&a| same(a)));
        }
    });
    b.nodes.cut.push(Box::new(move || {
        to_picker.borrow_mut().take();
        to_row.borrow_mut().take();
    }));
    let column = b.column(accent, space::SCALE[4]);
    b.live(column, swatches);
    let point = b.card(
        middle,
        tr("Point in a picture"),
        Some(tr("Press the picture, or use the arrow keys, Home or End.")),
        1.0,
    )?;
    let focal = FocalPoint::new(
        b.cx,
        b.tree,
        tr("Point that stays in view"),
        Rc::new(picture()),
        PICTURE,
    )?
    .says(point_says);
    focal.put(0.7, 0.4)?;
    b.live(point, focal);

    let card = b.card(
        row,
        tr("Colour picker"),
        Some(tr("Drag in the square or the hues, or type a hex value.")),
        1.0,
    )?;
    b.live(card, picker);
    Ok(())
}
