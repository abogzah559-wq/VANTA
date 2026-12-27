//! The Aesthetics page's App windows section (`04` S7): how every app's
//! window looks, set on it from outside through the desktop window
//! manager ([`crate::window_look`]): its corners, the line round it, what
//! its title bar is made of (Mica, Acrylic, Tabbed) and whether that is
//! dark. Windows 11 only: on Windows 10 the section is not there. The
//! title bars' materials need Windows 11 22H2; before it their choice is
//! greyed out and says so. A choice shows on every app window at once,
//! while VANTA runs.

use std::cell::RefCell;
use std::rc::{Rc, Weak};

use vanta_ui::layout::{Align, Kind, Props, Stack};
use vanta_ui::text::Style;
use vanta_ui::tokens::{space, TEXT_PRIMARY, TEXT_SECONDARY};
use vanta_ui::view::Builder;
use vanta_ui::widgets::choice::Toggle;
use vanta_ui::widgets::colour::ColorSwatchRow;
use vanta_ui::widgets::frame::{SettingGroup, SettingRow, Trailing};
use vanta_ui::widgets::label::Label;
use vanta_ui::widgets::pick::Segmented;
use vanta_ui::widgets::select::Select;
use vanta_ui::widgets::Widget;
use windows::core::Result;

use super::aesthetics_look::{index_of, names, swatch_at, swatch_colour, swatches, COLOURS};
use super::options::Index;
use super::page::Frame;
use super::settings::Spot;
use crate::i18n::{arabic, tr};
use crate::window_look::{self, Border, Corners, Saved, TitleBar};

/// The corners, as the choice shows them.
const CORNERS: [(Corners, &str); 3] = [
    (Corners::Windows, "Windows"),
    (Corners::Small, "Small"),
    (Corners::Square, "Square"),
];

/// The border's kinds.
const BORDERS: [(Border, &str); 4] = [
    (Border::Windows, "Windows"),
    (Border::Hidden, "Hidden"),
    (Border::Accent, "Accent colour"),
    (Border::Colour, "My colour"),
];

/// The title bars' materials.
const TITLE_BARS: [(TitleBar, &str); 4] = [
    (TitleBar::Windows, "Windows"),
    (TitleBar::Mica, "Mica"),
    (TitleBar::Acrylic, "Acrylic"),
    (TitleBar::DeepMica, "Tabbed"),
];

/// What the group is about.
const GROUP_CAPTION: &str =
    "Every app's window, while VANTA runs. Quitting gives each its own look back.";

const CORNERS_CAPTION: &str = "Of every app's window";
const BORDER_CAPTION: &str = "The thin line round every window";
const COLOUR_CAPTION: &str = "The line's colour, with My colour.";
const TITLE_CAPTION: &str = "What the top of a classic app's window is made of";
const TITLE_OLD: &str = "Title-bar materials need Windows 11 22H2 or newer.";
const DARK_CAPTION: &str = "Every app's title bar dark. Off, each gets back what its app chose.";

/// The section's controls while it shows.
struct Controls {
    corners: Segmented,
    border: Select,
    colour: ColorSwatchRow,
    title: Select,
    dark: Toggle,
}

thread_local! {
    /// The section's controls while it shows (its view keeps them).
    static SHOWN: RefCell<Weak<Controls>> = RefCell::default();
}

/// Whether the section is there: Windows 11.
pub fn offered() -> bool {
    crate::tweaks::is_windows_11()
}

/// Saves `change` to the look; every app window and the controls follow.
fn save(change: impl FnOnce(&mut Saved)) {
    let mut look = window_look::current();
    change(&mut look);
    window_look::set(&look);
    shown_again();
}

/// The controls show the saved look again.
pub fn shown_again() {
    let Some(c) = SHOWN.with(|s| s.borrow().upgrade()) else {
        return;
    };
    let look = window_look::current();
    let done = c
        .corners
        .select(index_of(&CORNERS, look.corners))
        .and_then(|()| c.border.set_chosen(Some(index_of(&BORDERS, look.border))))
        .and_then(|()| {
            c.colour
                .select(swatch_at(&COLOURS, Some(look.border_colour), false))
        })
        .and_then(|()| c.colour.set_enabled(look.border == Border::Colour))
        .and_then(|()| {
            c.title
                .set_chosen(Some(index_of(&TITLE_BARS, look.title_bar)))
        })
        .and_then(|()| c.dark.set_on(look.dark));
    if let Err(e) = done {
        crate::log::error("aesthetics", &e);
    }
}

/// Builds the section into the page's groups (nothing on Windows 10).
pub fn build(b: &mut Builder, frame: &Frame, page: usize, index: &mut Index<Spot>) -> Result<()> {
    if !offered() {
        return Ok(());
    }
    let cx = Rc::clone(b.cx());
    let column = b.tree().add(
        Kind::Stack(Stack::column().gap(space::SCALE[3])),
        Props {
            align: Some((Align::Stretch, Align::Start)),
            ..Props::default()
        },
    );
    b.tree().append(frame.groups(), column);
    let title = Label::new(&cx, b.tree(), tr("App windows"), Style::TITLE, TEXT_PRIMARY).heading();
    b.tree().append(column, title.node());
    b.still(title);
    let about = Label::new(
        &cx,
        b.tree(),
        tr(GROUP_CAPTION),
        Style::BODY,
        TEXT_SECONDARY,
    );
    b.tree().append(column, about.node());
    b.still(about);

    let look = window_look::current();
    let corners = Segmented::new(
        &cx,
        b.tree(),
        tr("Window corners"),
        &names(&CORNERS)
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        index_of(&CORNERS, look.corners),
    )?;
    corners.on_change(|i| save(|l| l.corners = CORNERS[i.min(CORNERS.len() - 1)].0));
    let layer = b.layer().clone();
    let border = Select::new(
        &cx,
        &layer,
        b.tree(),
        tr("Window border"),
        &names(&BORDERS),
        Some(index_of(&BORDERS, look.border)),
    )?;
    border.on_change(|i| save(|l| l.border = BORDERS[i.min(BORDERS.len() - 1)].0));
    let colour = swatches(b, "Border colour", &COLOURS, None)?;
    colour.select(swatch_at(&COLOURS, Some(look.border_colour), false))?;
    colour.set_enabled(look.border == Border::Colour)?;
    colour.on_change(|i| {
        if let Some(c) = swatch_colour(&COLOURS, i, false) {
            save(|l| l.border_colour = c);
        }
    });
    let title_bar = Select::new(
        &cx,
        &layer,
        b.tree(),
        tr("Title bars"),
        &names(&TITLE_BARS),
        Some(index_of(&TITLE_BARS, look.title_bar)),
    )?;
    let materials = window_look::title_bars_here();
    title_bar.set_enabled(materials)?;
    title_bar.on_change(|i| save(|l| l.title_bar = TITLE_BARS[i.min(TITLE_BARS.len() - 1)].0));
    let dark = Toggle::new(&cx, b.tree(), "")?.on(look.dark);
    dark.on_change(|on| save(|l| l.dark = on));

    let rows_of = [
        ("Window corners", CORNERS_CAPTION, corners.node()),
        ("Window border", BORDER_CAPTION, border.node()),
        ("Border colour", COLOUR_CAPTION, colour.node()),
        (
            "Title bars",
            if materials { TITLE_CAPTION } else { TITLE_OLD },
            title_bar.node(),
        ),
        ("Dark title bars", DARK_CAPTION, dark.node()),
    ];
    let mut rows = Vec::new();
    let mut spots = Vec::new();
    for (name, caption, control) in rows_of {
        let trailing = if name == "Dark title bars" {
            Trailing::Toggle(dark.clone())
        } else {
            Trailing::Control(control)
        };
        let row = SettingRow::new(&cx, b.tree(), None, tr(name), Some(tr(caption)), trailing)?;
        spots.push((name, row.node(), control));
        rows.push(row);
    }
    let group = SettingGroup::new(&cx, b.tree(), tr("App windows"), rows)?;
    b.tree().append(column, group.node());
    b.live(group);
    b.live(corners.clone());
    b.live(border.clone());
    b.live(colour.clone());
    b.live(title_bar.clone());
    for (name, row, control) in spots {
        index.add(
            name,
            arabic(name),
            ("Aesthetics", arabic("Aesthetics")),
            Spot {
                page,
                row,
                scroll: Some(frame.scroll().clone()),
                control: Some(control),
            },
        );
    }
    let controls = Rc::new(Controls {
        corners,
        border,
        colour,
        title: title_bar,
        dark,
    });
    SHOWN.with(|s| *s.borrow_mut() = Rc::downgrade(&controls));
    b.keep(controls);
    Ok(())
}
