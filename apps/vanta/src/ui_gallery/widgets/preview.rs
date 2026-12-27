//! The Preview page (F1.9): a preview stage as a page with a live preview
//! uses it (`02` §8): first, kept in view while the options under it
//! scroll; and a stage with nothing drawn on it yet.
//!
//! What it previews is a made-up overlay card over a frame of a game drawn
//! by code (`07`: the real surface comes with its page). The frame is a
//! picture, so it is the same in both themes and is not mirrored right to
//! left; the corners are the screen's.

use std::cell::Cell;
use std::rc::Rc;

use vanta_ui::layout::{Align, Grid, GridCell, Insets, Kind, NodeId, Props, Size, Stack, Track};
use vanta_ui::text::Style;
use vanta_ui::tokens::{
    radius, space, Theme, ACCENT_PRESETS, BG_INSET, TEXT_PRIMARY, TEXT_SECONDARY,
};
use vanta_ui::widgets::choice::Toggle;
use vanta_ui::widgets::colour::ColorButton;
use vanta_ui::widgets::frame::{SettingGroup, SettingRow, Trailing};
use vanta_ui::widgets::order::OrderGroup;
use vanta_ui::widgets::scroll::ScrollView;
use vanta_ui::widgets::select::Select;
use vanta_ui::widgets::stage::PreviewStage;
use vanta_ui::widgets::{line, line_height, plate, rect, Context, Widget};
use windows::core::Result;
use windows::Win32::Graphics::Direct2D::ID2D1DeviceContext;

use super::floating::corners;
use super::{Builder, Item};
use crate::home::game_frame;
use crate::i18n::{tr, trf};

/// The made-up readings the card shows.
const FPS: u32 = 144;
const FRAME_MS: f32 = 6.9;
/// How opaque the card's plate is over the frame.
const PLATE: f32 = 0.72;

/// What the options say the card shows.
struct Card {
    /// The screen's corner: top left, top right, bottom left, bottom right.
    corner: Cell<usize>,
    frame_rate: Cell<bool>,
    frame_time: Cell<bool>,
    plate: Cell<bool>,
}

pub(super) fn preview(b: &mut Builder, page: NodeId) -> Result<()> {
    // Two columns: the stage beside the empty stage's card, which is as
    // tall as it; under the stage, in the rest of the page's height, its
    // options' view. That view starts right under the stage, so that what
    // scrolls away goes under the stage's edge (their gap is inside it).
    let grid = b.tree.add(
        Kind::Grid(
            Grid::new(vec![Track::Flex(3.0), Track::Flex(2.0)])
                .rows(vec![Track::Auto, Track::Flex(1.0)])
                .gaps(space::CARD_GAP, 0.0),
        ),
        Props {
            flex: 1.0,
            align: Some((Align::Stretch, Align::Stretch)),
            ..Props::default()
        },
    );
    b.tree.append(page, grid);

    let card = Rc::new(Card {
        corner: Cell::new(0),
        frame_rate: Cell::new(true),
        frame_time: Cell::new(true),
        plate: Cell::new(true),
    });
    let stage = PreviewStage::new(b.cx, b.tree, tr("Overlay preview"))?;
    let cx = Rc::clone(b.cx);
    let shown = Rc::clone(&card);
    stage.paint(move |dc, size| {
        game_frame::paint(dc, size)?;
        overlay_card(&cx, dc, size, &shown)
    })?;
    let node = stage.node();
    b.live(grid, stage.clone());
    place(b, node, GridCell::at(0, 0), Align::Start);

    // The options, under it, down to the window's foot (the page leaves
    // its foot to this view): the gutter is the view's last room.
    let content = b.tree.add(
        Kind::Stack(Stack::column().gap(space::SCALE[2])),
        Props::default(),
    );
    let room = b.tree.add(
        Kind::Padding(Insets {
            top: space::CARD_GAP,
            bottom: space::PAGE_GUTTER,
            ..Insets::default()
        }),
        Props::default(),
    );
    b.tree.append(room, content);
    let title = b.kit.label(b.tree, tr("Overlay"), Style::BODY_STRONG);
    b.tree.append(content, title);
    let position = Select::new(b.cx, b.layer, b.tree, tr("Position"), &corners(), Some(0))?;
    let position_row = SettingRow::new(
        b.cx,
        b.tree,
        None,
        tr("Position"),
        Some(tr("The corner of the screen the overlay sits in.")),
        Trailing::Control(position.node()),
    )?;
    let plate_row = toggle_row(
        b,
        &stage,
        &card,
        tr("Background"),
        tr("A dark plate behind the numbers."),
        |c| &c.plate,
        None,
    )?;
    // With neither line shown the card is gone, and where it sits and its
    // plate have nothing to act on: their rows turn off, as Windows'
    // Settings turns off what depends on a switch that is off.
    let follow: Rc<dyn Fn(&Card)> = {
        let (row, select, plate) = (position_row.clone(), position.clone(), plate_row.clone());
        Rc::new(move |c: &Card| {
            let on = c.frame_rate.get() || c.frame_time.get();
            let _ = row.set_enabled(on);
            let _ = select.set_enabled(on);
            let _ = plate.set_enabled(on);
        })
    };
    let rows = vec![
        position_row,
        toggle_row(
            b,
            &stage,
            &card,
            tr("Frame rate"),
            tr("Frames drawn each second."),
            |c| &c.frame_rate,
            Some(Rc::clone(&follow)),
        )?,
        toggle_row(
            b,
            &stage,
            &card,
            tr("Frame time"),
            tr("How long the last frame took."),
            |c| &c.frame_time,
            Some(follow),
        )?,
        plate_row,
    ];
    let group = SettingGroup::new(b.cx, b.tree, tr("Overlay"), rows)?;
    let group_node = group.node();
    b.tree.append(content, group_node);
    let view = ScrollView::new(b.cx, b.tree, room, tr("Overlay options"))?;
    let view_node = view.node();
    b.live(grid, view);
    place(b, view_node, GridCell::at(1, 0), Align::Stretch);
    // Shown after the view, which holds them.
    b.nodes.items.push(Item::Label {
        node: title,
        text: tr("Overlay").to_owned(),
        style: Style::BODY_STRONG,
        colour: TEXT_PRIMARY,
    });
    b.floating(group);
    {
        let stage = stage.clone();
        let card = Rc::clone(&card);
        position.on_change(move |i| {
            card.corner.set(i);
            let _ = stage.repaint();
        });
    }
    b.floating(position);

    let empty = b.card_at(
        grid,
        GridCell::at(0, 1),
        tr("An empty stage"),
        Some(tr("What a stage shows before anything is drawn on it.")),
    )?;
    let bare = PreviewStage::new(b.cx, b.tree, tr("An empty stage"))?.nested()?;
    let node = bare.node();
    b.live(empty, bare);
    // As wide as the card.
    let props = b.tree.props(node);
    b.tree.set_props(
        node,
        Props {
            align: Some((Align::Stretch, Align::Start)),
            ..props
        },
    );
    ordered(b, grid)
}

/// Under the empty stage: rows the user puts in order, each with a colour
/// that a press changes.
fn ordered(b: &mut Builder, grid: NodeId) -> Result<()> {
    let colours = [tr("Violet"), tr("Blue"), tr("Teal"), tr("Green")];
    let mut rows = Vec::new();
    let mut buttons = Vec::new();
    for (i, name) in [tr("Memory"), tr("Network"), tr("Battery"), tr("Clock")]
        .into_iter()
        .enumerate()
    {
        let button = ColorButton::new(
            b.cx,
            b.tree,
            &trf("Colour of {}", &[&name]),
            ACCENT_PRESETS[i],
            colours[i],
        )?;
        let shown = Cell::new(i);
        let me = button.clone();
        button.on_press(move |_| {
            let next = (shown.get() + 1) % colours.len();
            shown.set(next);
            let _ = me.set_colour(ACCENT_PRESETS[next], colours[next]);
        });
        let row = SettingRow::new(
            b.cx,
            b.tree,
            None,
            name,
            None,
            Trailing::Control(button.node()),
        )?;
        rows.push((row, trf("Place of {}", &[&name])));
        buttons.push(button);
    }
    let list = OrderGroup::new(
        b.cx,
        b.tree,
        tr("Readings"),
        rows,
        |i, n| trf("{} of {}", &[&i, &n]),
        None,
    )?;
    let under = b.tree.add(
        Kind::Padding(Insets {
            top: space::CARD_GAP,
            ..Insets::default()
        }),
        Props {
            cell: GridCell::at(1, 1),
            align: Some((Align::Stretch, Align::Start)),
            ..Props::default()
        },
    );
    b.tree.append(grid, under);
    let props = b.tree.props(list.node());
    b.tree.set_props(
        list.node(),
        Props {
            align: Some((Align::Stretch, Align::Start)),
            ..props
        },
    );
    b.live(under, list);
    for button in buttons {
        b.floating(button);
    }
    Ok(())
}

/// Puts `node` in `cell` of the page's grid, as wide as its column and
/// `vertical` in its row.
fn place(b: &mut Builder, node: NodeId, cell: GridCell, vertical: Align) {
    let props = b.tree.props(node);
    b.tree.set_props(
        node,
        Props {
            cell,
            align: Some((Align::Stretch, vertical)),
            ..props
        },
    );
}

/// Told the card after a row's switch turned it over.
type Then = Option<Rc<dyn Fn(&Card)>>;

/// A row whose switch turns over what `of` picks of the card; `then` is
/// told the card after.
fn toggle_row(
    b: &mut Builder,
    stage: &PreviewStage,
    card: &Rc<Card>,
    title: &str,
    caption: &str,
    of: fn(&Card) -> &Cell<bool>,
    then: Then,
) -> Result<SettingRow> {
    let toggle = Toggle::new(b.cx, b.tree, "")?.on(of(card).get());
    let stage = stage.clone();
    let card = Rc::clone(card);
    toggle.on_change(move |on| {
        of(&card).set(on);
        let _ = stage.repaint();
        if let Some(then) = &then {
            then(&card);
        }
    });
    SettingRow::new(
        b.cx,
        b.tree,
        None,
        title,
        Some(caption),
        Trailing::Toggle(toggle),
    )
}

/// The overlay's card, as the options say, a gap in from its corner.
fn overlay_card(cx: &Context, dc: &ID2D1DeviceContext, size: Size, card: &Card) -> Result<()> {
    let mut lines = Vec::new();
    if card.frame_rate.get() {
        lines.push((trf("{} FPS", &[&FPS]), TEXT_PRIMARY));
    }
    if card.frame_time.get() {
        lines.push((trf("{} ms", &[&format!("{FRAME_MS:.1}")]), TEXT_SECONDARY));
    }
    if lines.is_empty() {
        return Ok(());
    }
    let style = Style::BODY_STRONG.number();
    let pad = space::SCALE[3];
    let gap = space::SCALE[1];
    let line_h = line_height(cx, style);
    let mut widest: f32 = 0.0;
    for (text, _) in &lines {
        let s = cx
            .text
            .measure(text, style, cx.para().single_line(), f32::INFINITY)?;
        widest = widest.max(s.w.ceil());
    }
    let n = lines.len() as f32;
    let (cw, ch) = (widest + 2.0 * pad, n * line_h + (n - 1.0) * gap + 2.0 * pad);
    let inset = space::SCALE[4];
    let corner = card.corner.get();
    let x = if corner.is_multiple_of(2) {
        inset
    } else {
        size.w - inset - cw
    };
    let y = if corner < 2 {
        inset
    } else {
        size.h - inset - ch
    };
    if card.plate.get() {
        let fill = BG_INSET.get(Theme::Dark).with_alpha(PLATE);
        plate(dc, rect(x, y, cw, ch), [radius::SM; 4], fill, None)?;
    }
    // The text runs from the card's start edge.
    let start = if cx.rtl() {
        size.w - x - cw + pad
    } else {
        x + pad
    };
    for (i, (text, token)) in lines.iter().enumerate() {
        let mid = y + pad + i as f32 * (line_h + gap) + line_h / 2.0;
        line(
            cx,
            dc,
            text,
            style,
            token.get(Theme::Dark),
            start,
            mid,
            widest,
            size.w,
        )?;
    }
    Ok(())
}
