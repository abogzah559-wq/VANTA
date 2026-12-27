//! The Shortcuts page (F1.9): a hotkey field in every state, and three
//! actions' shortcuts to set by pressing them, with what the app says
//! under a field.

use std::cell::RefCell;
use std::rc::Rc;

use vanta_ui::layout::{Align, Grid, GridCell, Kind, NodeId, Props, Size, Stack, Track};
use vanta_ui::tokens::space;
use vanta_ui::tokens::widget::FIELD;
use vanta_ui::widgets::field::{Level, Note};
use vanta_ui::widgets::hotkey::{Hotkey, HotkeyField, HotkeyWords};
use vanta_ui::widgets::Widget;
use windows::core::Result;

use super::fields::wide;
use super::{held, side_by_side, Builder, Pinner, State};
use crate::home::keys::cap_name;
use crate::i18n::{tr, trf};

/// A field for `name`'s shortcut.
fn field(b: &mut Builder, name: &str, hotkey: Option<Hotkey>) -> Result<HotkeyField> {
    HotkeyField::new(
        b.cx,
        b.tree,
        &HotkeyWords {
            name,
            placeholder: tr("None"),
            prompt: tr("Press the new shortcut…"),
        },
        cap_name,
        hotkey,
    )
}

/// Ctrl+Shift+S.
const CTRL_SHIFT_S: Hotkey = Hotkey::new(0x53).ctrl().shift();

/// The table's field: with a shortcut, or without one.
fn field_of(
    b: &mut Builder,
    column: usize,
    state: State,
) -> Result<(Rc<dyn Widget>, Option<Pinner>)> {
    let hotkey = (column == 0).then_some(CTRL_SHIFT_S);
    let f = field(b, tr("Shortcut"), hotkey)?;
    f.set_enabled(state.enabled())?;
    held(f)
}

/// What the page says under field `i` of `fields` (for `actions`): the
/// shortcut another action has already, or a caution for the Win key.
fn note_for(i: usize, fields: &[HotkeyField], actions: &[&str]) -> Option<Note> {
    let hotkey = fields[i].hotkey()?;
    let other = (0..fields.len()).find(|&j| j != i && fields[j].hotkey() == Some(hotkey));
    if let Some(j) = other {
        return Some(Note {
            level: Level::Danger,
            text: trf("“{}” already uses this shortcut.", &[&actions[j]]),
        });
    }
    if hotkey.win || matches!(hotkey.key, 0x5B | 0x5C) {
        return Some(Note {
            level: Level::Warn,
            text: tr("Windows may take shortcuts with the Windows key before VANTA.").to_owned(),
        });
    }
    None
}

/// Rows with a caption at their start, level with the field beside it
/// whatever the note under the field adds: the nodes the fields go in,
/// which take the rest of the card's width. The rows are as far apart as
/// the table's beside them.
fn rows(b: &mut Builder, parent: NodeId, captions: &[&str]) -> Vec<NodeId> {
    let grid = b.tree.add(
        Kind::Grid(
            Grid::new(vec![Track::Auto, Track::Flex(1.0)]).gaps(space::SCALE[6], space::SCALE[3]),
        ),
        Props::aligned(Align::Stretch, Align::Start),
    );
    b.tree.append(parent, grid);
    let mut rows = Vec::new();
    for (r, &caption) in captions.iter().enumerate() {
        // As high as a field, the caption in its middle.
        let line = b.tree.add(
            Kind::Overlay,
            Props {
                cell: GridCell::at(r, 0),
                align: Some((Align::Start, Align::Start)),
                min: Size::new(0.0, FIELD),
                max: Size::new(f32::INFINITY, FIELD),
                ..Props::default()
            },
        );
        b.tree.append(grid, line);
        let label = b.caption(line, caption);
        b.tree.set_props(
            label,
            Props {
                align: Some((Align::Start, Align::Center)),
                ..Props::default()
            },
        );
        let row = b.tree.add(
            Kind::Stack(Stack::column().align(Align::Stretch)),
            Props {
                cell: GridCell::at(r, 1),
                align: Some((Align::Stretch, Align::Start)),
                ..Props::default()
            },
        );
        b.tree.append(grid, row);
        rows.push(row);
    }
    rows
}

pub(super) fn shortcuts(b: &mut Builder, page: NodeId) -> Result<()> {
    let row = side_by_side(b, page);
    let states = b.card(row, tr("States"), None, 0.0)?;
    // The fields fill their columns: their names start where they do.
    b.heads = Align::Start;
    b.table_of(
        states,
        &[],
        &[tr("With a shortcut"), tr("Empty")],
        &State::ALL,
        None,
        field_of,
    )?;
    b.heads = Align::Center;

    let card = b.card(
        row,
        tr("Shortcuts to try"),
        Some(tr("Click a field or press Enter, then the keys: Enter keeps them, Esc undoes, Backspace clears; mouse buttons 4 and 5 count too.")),
        1.0,
    )?;
    let actions = [
        tr("Save the replay"),
        tr("Take a screenshot"),
        tr("Mute the microphone"),
    ];
    let shortcuts = [
        Hotkey::new(0x79).alt(),
        Hotkey::new(0x70).alt(),
        Hotkey::new(0x4D).ctrl().alt(),
    ];
    let rows = rows(b, card, &actions);
    let mut fields = Vec::new();
    for ((&action, &shortcut), &row) in actions.iter().zip(&shortcuts).zip(&rows) {
        let f = field(b, action, Some(shortcut))?;
        fields.push(f.clone());
        let node = f.node();
        b.live(row, f);
        wide(b, node);
    }
    // A change can make or end a clash with another field: each says
    // again what it should.
    let all = Rc::new(RefCell::new(fields.clone()));
    for f in &fields {
        let all = Rc::clone(&all);
        let cx = Rc::clone(b.cx);
        f.on_change(move |_| {
            let fields = all.borrow().clone();
            cx.change_tree(move |tree| {
                for (i, f) in fields.iter().enumerate() {
                    let _ = f.set_note(tree, note_for(i, &fields, &actions));
                }
            });
        });
    }
    b.nodes.cut.push(Box::new(move || all.borrow_mut().clear()));
    Ok(())
}
