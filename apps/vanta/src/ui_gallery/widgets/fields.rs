//! The Fields page (F1.9): text fields and search fields in every state,
//! their notes, and two to type in.

use std::cell::RefCell;
use std::rc::Rc;

use vanta_ui::layout::{Align, Grid, GridCell, Kind, NodeId, Props, Size, Stack, Track};
use vanta_ui::tokens::space;
use vanta_ui::widgets::field::{Level, Note, TextField};
use vanta_ui::widgets::Widget;
use windows::core::Result;

use super::{held, side_by_side, Builder, Pinner, State};
use crate::i18n::tr;

/// A text field has no look of its own when pressed (as WinUI's TextBox).
const STATES: [State; 4] = [State::Rest, State::Hover, State::Focus, State::Disabled];

/// The table's three kinds: empty, with text, a search field.
fn field_of(b: &mut Builder, c: usize, state: State) -> Result<(Rc<dyn Widget>, Option<Pinner>)> {
    let f = match c {
        2 => TextField::search(
            b.cx,
            b.tree,
            tr("Search the settings"),
            tr("Search the settings"),
        )?,
        _ => TextField::new(
            b.cx,
            b.tree,
            tr("Profile name"),
            tr("For example, Quiet evening"),
        )?,
    };
    f.name_clear(tr("Clear the text"));
    if c == 1 {
        f.set_text(tr("Quiet evening"))?;
    }
    f.set_enabled(state.enabled())?;
    held(f)
}

pub(super) fn fields(b: &mut Builder, page: NodeId) -> Result<()> {
    let states = b.card(page, tr("States"), None, 0.0)?;
    // The columns' names over the fields' start, as a field's header.
    b.heads = Align::Start;
    b.table_of(
        states,
        &[],
        &[tr("Empty"), tr("With text"), tr("Search")],
        &STATES,
        None,
        field_of,
    )?;
    b.heads = Align::Center;

    let row = side_by_side(b, page);
    let notes = b.card(row, tr("Notes"), None, 1.0)?;
    // Each field under its name and over its note, two to a row, as wide
    // as their column.
    let grid = b.tree.add(
        Kind::Grid(
            Grid::new(vec![Track::Flex(1.0), Track::Flex(1.0)])
                .gaps(space::SCALE[4], space::SCALE[4]),
        ),
        Props::aligned(Align::Stretch, Align::Start),
    );
    b.tree.append(notes, grid);
    for (i, (level, label, text, note)) in [
        (
            Level::Info,
            tr("Folder for recordings"),
            "D:\\Videos\\VANTA",
            tr("About 200 MB a minute."),
        ),
        (
            Level::Warn,
            tr("Profile name"),
            tr("Evenings with the fans at their quietest"),
            tr("Long names are cut short."),
        ),
        (
            Level::Danger,
            tr("Profile name"),
            "",
            tr("A profile needs a name."),
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let group = b.tree.add(
            Kind::Stack(Stack::column().gap(space::SCALE[1]).align(Align::Stretch)),
            Props {
                cell: GridCell::at(i / 2, i % 2),
                align: Some((Align::Stretch, Align::Start)),
                ..Props::default()
            },
        );
        b.tree.append(grid, group);
        b.caption(group, label);
        let f = TextField::new(b.cx, b.tree, label, tr("For example, Quiet evening"))?;
        f.set_text(text)?;
        f.set_note(
            b.tree,
            Some(Note {
                level,
                text: note.to_owned(),
            }),
        )?;
        let node = f.node();
        b.still(group, f);
        wide(b, node);
    }

    let try_it = b.card(
        row,
        tr("Try it"),
        Some(tr("Type, select with the pointer or Shift and the arrows, copy and paste. Escape empties the search field.")),
        1.0,
    )?;
    let column = b.column(try_it, space::SCALE[4]);
    let name = TextField::new(
        b.cx,
        b.tree,
        tr("Profile name"),
        tr("For example, Quiet evening"),
    )?;
    name.name_clear(tr("Clear the text"));
    name.set_max(40);
    // Empty, it says so; the note goes as soon as there is a name.
    let link = Rc::new(RefCell::new(Some(name.clone())));
    let l = Rc::clone(&link);
    let cx = Rc::clone(b.cx);
    name.on_change(move |text| {
        let Some(f) = l.borrow().clone() else {
            return;
        };
        let note = text.trim().is_empty().then(|| Note {
            level: Level::Danger,
            text: tr("A profile needs a name.").to_owned(),
        });
        if f.note() != note {
            cx.change_tree(move |tree| {
                let _ = f.set_note(tree, note);
            });
        }
    });
    b.nodes.cut.push(Box::new(move || {
        link.borrow_mut().take();
    }));
    let group = b.column(column, space::SCALE[1]);
    b.caption(group, tr("Profile name"));
    b.live(group, name);
    let search = TextField::search(
        b.cx,
        b.tree,
        tr("Search the settings"),
        tr("Search the settings"),
    )?;
    search.name_clear(tr("Clear the text"));
    b.live(column, search);
    // A text area: Enter starts a line, the arrows go up and down them.
    // As wide as the fields above it (stretched, it took its caption's
    // width and cut its placeholder).
    let area = TextField::area(
        b.cx,
        b.tree,
        tr("Quick notes"),
        tr("Jot something down…"),
        4,
    )?;
    let group = b.column(column, space::SCALE[1]);
    b.caption(group, tr("Quick notes"));
    b.live(group, area);
    Ok(())
}

/// `node` (a field's) as wide as its place.
pub(super) fn wide(b: &mut Builder, node: NodeId) {
    let props = b.tree.props(node);
    b.tree.set_props(
        node,
        Props {
            min: Size::ZERO,
            max: Size::INFINITE,
            align: Some((Align::Stretch, Align::Start)),
            ..props
        },
    );
}
