//! A surface wearing a theme on a stage (`07` P9, `04` S6): the glass
//! plate the island and the overlay are made of, the theme behind it as
//! [`super::theme::Backing`] shows it there, its scrim and its halftone
//! with it, and a little writing in the theme's own colours. The theme
//! picker's cards and the crop's preview are made of these.

use std::cell::Cell;
use std::rc::Rc;

use vanta_core::theme::Look;
use vanta_ui::glass::{Backdrop, Kind, Material, Plate};
use vanta_ui::layout::Direction;
use vanta_ui::text::{Para, Style, Text};
use vanta_ui::tokens::{space, Color, Theme, TEXT_PRIMARY, TEXT_SECONDARY};
use vanta_ui::widgets::{plate, rect, Context, Drawing};
use windows::core::Result;
use windows::Win32::Graphics::Direct2D::ID2D1DeviceContext;
use windows::UI::Composition::ContainerVisual;
use windows_numerics::{Vector2, Vector3};

use super::bar_parts::colour;
use super::theme::{Backing, Place, Still};

/// How high the sample's progress line is, and how much of it is done.
const LINE: f32 = 4.0;
const DONE: f32 = 0.6;
/// The track of the line, as much of the secondary text's colour.
const TRACK: f32 = 0.35;
/// The time the sample shows: the hour of Windows' own pictures.
const TIME: &str = "12:45";

/// What a sample has written on it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Writing {
    /// A line of the island's media page along its foot: the time over a
    /// progress line.
    Media,
    /// The time in its middle: the island at rest.
    Time,
}

/// Where a sample is and what it stands for.
#[derive(Clone, Copy)]
pub struct Spot {
    pub at: (f32, f32),
    pub size: (f32, f32),
    /// Its corners' radius.
    pub radius: f32,
    /// Pixels a DIP.
    pub scale: f32,
    pub place: Place,
    pub glass: Kind,
    pub writing: Writing,
}

/// The colours of the writing.
#[derive(Clone, Copy, PartialEq)]
struct Colours {
    text: Color,
    second: Color,
    accent: Color,
}

/// A surface wearing a theme (see the module).
pub struct Sample {
    cx: Rc<Context>,
    holder: ContainerVisual,
    _glass: Plate,
    backing: Rc<Backing>,
    writing: Drawing,
    colours: Rc<Cell<Colours>>,
}

impl Sample {
    /// One in `parent`, wearing `still` (none: its own glass).
    pub fn new(
        cx: &Rc<Context>,
        parent: &ContainerVisual,
        spot: Spot,
        still: Option<&Still>,
    ) -> Result<Self> {
        let ui = &cx.ui;
        let (w, h) = spot.size;
        let holder = ui.compositor().CreateContainerVisual()?;
        holder.SetOffset(Vector3 {
            X: spot.at.0,
            Y: spot.at.1,
            Z: 0.0,
        })?;
        holder.SetSize(Vector2 { X: w, Y: h })?;
        parent.Children()?.InsertAtTop(&holder)?;
        let glass = Plate::new(
            ui,
            Material::new(spot.glass),
            Backdrop::Window,
            spot.radius,
            Theme::Dark,
            spot.scale,
        )?;
        glass.show_shadow(false)?;
        glass.set_size(ui, w, h)?;
        holder.Children()?.InsertAtBottom(glass.visual())?;
        let backing = Backing::of(
            ui,
            still,
            &glass,
            spot.place,
            &[spot.size],
            super::theme::dimmest(),
        )?;
        let colours = Rc::new(Cell::new(colours(cx, backing.look().as_ref())));
        let writing = {
            let (colours, text, direction) = (Rc::clone(&colours), ui.text()?, cx.direction);
            Drawing::on(
                ui,
                spot.scale,
                &holder,
                spot.size,
                Box::new(move |dc, _| {
                    write(dc, &text, direction, spot.size, spot.writing, colours.get())
                }),
            )?
        };
        super::theme::text_shadow(ui, writing.visual(), backing.shows())?;
        Ok(Self {
            cx: Rc::clone(cx),
            holder,
            _glass: glass,
            backing,
            writing,
            colours,
        })
    }

    /// It wears `still` from now on.
    pub fn show(&self, still: Option<&Still>) -> Result<()> {
        self.backing.set_still(&self.cx.ui, still)?;
        let now = colours(&self.cx, self.backing.look().as_ref());
        if self.colours.replace(now) != now {
            self.writing.repaint()?;
        }
        super::theme::text_shadow(&self.cx.ui, self.writing.visual(), self.backing.shows())
    }

    /// How the theme is drawn there now (none: no theme).
    pub fn look(&self) -> Option<Look> {
        self.backing.look()
    }
}

impl Drop for Sample {
    fn drop(&mut self) {
        let _ = self
            .holder
            .Parent()
            .and_then(|p| p.Children()?.Remove(&self.holder));
    }
}

/// The writing's colours: `look`'s, or the glass's own.
fn colours(cx: &Context, look: Option<&Look>) -> Colours {
    match look {
        Some(l) => Colours {
            text: colour(l.text, 1.0),
            second: colour(l.secondary, 1.0),
            accent: colour(l.accent, 1.0),
        },
        None => Colours {
            text: TEXT_PRIMARY.get(Theme::Dark),
            second: TEXT_SECONDARY.get(Theme::Dark),
            accent: cx.accent,
        },
    }
}

fn write(
    dc: &ID2D1DeviceContext,
    text: &Text,
    direction: Direction,
    (w, h): (f32, f32),
    writing: Writing,
    c: Colours,
) -> Result<()> {
    let para = Para::new(direction).single_line();
    let style = match writing {
        Writing::Media => Style::TITLE,
        Writing::Time => Style::BODY_STRONG,
    };
    let time = text.layout(TIME, style, para, f32::INFINITY)?;
    let size = time.size();
    match writing {
        Writing::Media => {
            let pad = space::SCALE[3];
            let rtl = direction == Direction::Rtl;
            let foot = h - pad - LINE;
            let x = if rtl { w - pad - size.w } else { pad };
            time.draw(dc, x, foot - space::SCALE[1] - size.h, c.text)?;
            let long = w - 2.0 * pad;
            let corners = [LINE / 2.0; 4];
            let track = c.second.with_alpha(TRACK);
            plate(dc, rect(pad, foot, long, LINE), corners, track, None)?;
            let from = if rtl { pad + long * (1.0 - DONE) } else { pad };
            plate(
                dc,
                rect(from, foot, long * DONE, LINE),
                corners,
                c.accent,
                None,
            )
        }
        Writing::Time => time.draw(dc, (w - size.w) / 2.0, (h - size.h) / 2.0, c.text),
    }
}
