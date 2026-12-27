//! The Aesthetics page's note while what a section changes shows nowhere:
//! the taskbar's look, the clock and the weather are drawn on the VANTA
//! bar, which is off at first. Chosen meanwhile they are kept and show in
//! the page's preview; the note says so, over the section, and turns the
//! bar on.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use vanta_ui::layout::NodeId;
use vanta_ui::view::Builder;
use vanta_ui::widgets::status::{Banner, Tone};
use vanta_ui::widgets::{Context, Widget};
use windows::core::Result;

use crate::i18n::tr;

/// What a section changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Of {
    Bar,
    Clock,
    Weather,
}

impl Of {
    fn says(self) -> &'static str {
        match self {
            Of::Bar => "The VANTA bar is off. What you choose here shows in the preview above, and on your taskbar once the bar is on.",
            Of::Clock => "The VANTA bar is off, and the clock is drawn on it. What you choose here shows in the preview above until the bar, or Without the VANTA bar, is on.",
            Of::Weather => "The VANTA bar is off, and the weather is drawn on it. What you choose here shows in the preview above until the bar is on.",
        }
    }

    /// Whether what it changes shows somewhere but on the page.
    fn seen(self) -> bool {
        super::bar::on() || (self == Of::Clock && super::clock_free::wanted())
    }
}

/// A section's note, in the section's column under its title.
struct Note {
    cx: Rc<Context>,
    column: NodeId,
    of: Of,
    banner: Banner,
    /// Whether it is in its place.
    shown: Rc<Cell<bool>>,
}

thread_local! {
    /// The notes of the page while it shows (its view keeps them).
    static NOTES: RefCell<Vec<Weak<Note>>> = const { RefCell::new(Vec::new()) };
}

impl Note {
    /// In its place while the section shows nowhere, else left out.
    fn follow(&self) {
        let (column, banner, off) = (self.column, self.banner.node(), !self.of.seen());
        let says = Rc::clone(&self.shown);
        self.cx.change_tree(move |tree| {
            says.set(off);
            let shown = tree.children(column).contains(&banner);
            if off && !shown {
                tree.insert(column, 1, banner);
            } else if !off && shown {
                tree.detach(banner);
            }
        });
    }
}

/// The note of the section whose `column` holds its title so far.
pub(super) fn note(b: &mut Builder, column: NodeId, of: Of) -> Result<()> {
    let cx = Rc::clone(b.cx());
    let banner = Banner::new(
        &cx,
        b.tree(),
        Tone::Info,
        tr(of.says()),
        Some(tr("Turn on the VANTA bar")),
    )?;
    if let Some(action) = banner.action() {
        action.on_invoke(|| {
            if let Some(app) = super::App::running() {
                if let Err(e) = app.set_bar(true) {
                    crate::log::error("aesthetics", &e);
                }
            }
        });
    }
    b.tree().append(column, banner.node());
    b.live(banner.clone());
    let note = Rc::new(Note {
        cx,
        column,
        of,
        banner,
        shown: Rc::new(Cell::new(true)),
    });
    NOTES.with(|n| {
        let mut n = n.borrow_mut();
        n.retain(|n| n.strong_count() > 0);
        n.push(Rc::downgrade(&note));
    });
    note.follow();
    b.keep(note);
    Ok(())
}

/// Which of the page's sections say so now, in its order (tests).
pub fn sections() -> Vec<bool> {
    let notes = NOTES.with(|n| {
        n.borrow()
            .iter()
            .filter_map(Weak::upgrade)
            .collect::<Vec<_>>()
    });
    notes.iter().map(|n| n.shown.get()).collect()
}

/// The bar, or the clock without it, was turned on or off.
pub fn follow() {
    let notes: Vec<Rc<Note>> =
        NOTES.with(|n| n.borrow().iter().filter_map(Weak::upgrade).collect());
    for n in notes {
        n.follow();
    }
}
