//! The Title bar page: while it is on show, the Gallery's window wears
//! VANTA's own title bar (`02` §7, §8) in place of Windows' caption; the
//! page says what it does, and shows its buttons in each state.

use std::rc::Rc;

use vanta_ui::icon::{fill, Outline};
use vanta_ui::layout::{Align, Grid, GridCell, Kind, NodeId, Props, Track};
use vanta_ui::surface::Paint;
use vanta_ui::text::Style;
use vanta_ui::tokens::{space, TEXT_PRIMARY, TEXT_SECONDARY};
use vanta_ui::widgets::titlebar::{TitleBar, Words};
use vanta_ui::widgets::{Pin, Widget};
use windows::core::{Error, Result};
use windows::Win32::Foundation::E_INVALIDARG;

use super::sidebar::{EAGLE, EAGLE_VIEW};
use super::{side_by_side, Builder, Item};
use crate::i18n::tr;

pub(super) fn titlebar(b: &mut Builder, page: NodeId) -> Result<()> {
    let eagle = Outline::from_svg(EAGLE).map_err(|e| Error::new(E_INVALIDARG, e))?;
    let colour = b.cx.colour(TEXT_PRIMARY);
    let mark: Paint = Box::new(move |dc, s| {
        fill(
            dc,
            &eagle,
            EAGLE_VIEW,
            (0.0, 0.0),
            s.Width.min(s.Height),
            colour,
        )
    });
    let words = Words {
        title: tr("VANTA Gallery"),
        minimize: tr("Minimise"),
        maximize: tr("Maximise"),
        restore: tr("Restore"),
        close: tr("Close"),
    };
    let bar = TitleBar::new(b.cx, b.tree, &words, Some(mark))?;
    let node = bar.node();
    let top = b.top;
    b.live(top, bar.clone());
    // Across the window's top.
    let props = b.tree.props(node);
    b.tree.set_props(
        node,
        Props {
            align: Some((Align::Stretch, Align::Start)),
            ..props
        },
    );
    b.nodes
        .tipped
        .push(Box::new(move |tips| bar.use_tips(tips)));

    // Its buttons in each state, held as the other pages' tables hold
    // theirs (the bar above shows them so only under the pointer, or with
    // the window away or maximised), beside what to try on the bar.
    let row = side_by_side(b, page);
    let states = b.card(row, tr("States"), None, 0.0)?;
    let grid = b.tree.add(
        Kind::Grid(
            Grid::new(vec![Track::Auto, Track::Auto]).gaps(space::SCALE[6], space::SCALE[3]),
        ),
        Props::aligned(Align::Start, Align::Start),
    );
    b.tree.append(states, grid);
    let words = Words { title: "", ..words };
    for (r, (name, pin, frame)) in [
        (tr("At rest"), None, None),
        (tr("Hovered"), Some(Pin::Hover), None),
        (tr("Pressed"), Some(Pin::Press), None),
        (tr("Window inactive"), None, Some((false, false))),
        (tr("Window maximised"), None, Some((true, true))),
    ]
    .into_iter()
    .enumerate()
    {
        b.cell(grid, name, GridCell::at(r, 0), Align::Start);
        let held = TitleBar::new(b.cx, b.tree, &words, None)?;
        if let Some((maximized, active)) = frame {
            held.set_frame(maximized, active)?;
        }
        let node = held.node();
        let props = b.tree.props(node);
        b.tree.set_props(
            node,
            Props {
                cell: GridCell::at(r, 1),
                align: Some((Align::Center, Align::Center)),
                ..props
            },
        );
        b.tree.append(grid, node);
        let held: Rc<dyn Widget> = Rc::new(held);
        b.nodes.items.push(Item::Widget(Rc::clone(&held)));
        if let Some(pin) = pin {
            b.nodes.pins.push(Box::new(move || held.pin(Some(pin))));
        }
    }

    let content = b.card(row, tr("This window's title bar"), None, 1.0)?;
    // Windows 10 has no snap layouts.
    let snap = crate::tweaks::is_windows_11()
        .then(|| tr("Rest the pointer on the maximise button: Windows 11 shows its snap layouts."));
    for line in [
        Some(tr(
            "Drag it to move the window; double-click it to maximise or restore it.",
        )),
        snap,
        Some(tr(
            "Right-click it, or press Alt+Space, for the window's menu.",
        )),
    ]
    .into_iter()
    .flatten()
    {
        b.label(content, line, Style::BODY, TEXT_SECONDARY);
    }
    Ok(())
}
