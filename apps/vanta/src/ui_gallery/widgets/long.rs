//! The Long lists page (F1.9): a list of 300 clips and a grid of 300
//! icons, of which only the rows near the view are made (the F1 budget's
//! list, which `xtask measure --frames` watches scroll).

use std::rc::Rc;

use vanta_ui::icon::Icon;
use vanta_ui::layout::{Align, Kind, NodeId, Props, Size};
use vanta_ui::tokens::space;
use vanta_ui::tokens::widget::{BUTTON_LARGE, ROW_TWO_LINES};
use vanta_ui::widgets::button::{Button, IconButton, Variant};
use vanta_ui::widgets::choice::Checkbox;
use vanta_ui::widgets::frame::{EmptyState, SettingRow, Trailing};
use vanta_ui::widgets::list::VirtualList;
use vanta_ui::widgets::{Checked, Widget};
use windows::core::Result;

use super::{side_by_side, Builder};
use crate::i18n::{tr, trf};

/// Rows in the list and cells in the grid.
pub const ROWS: usize = 300;

/// Clip `i`'s length (m:ss) and size in MB: made up, the same each time.
fn clip(i: usize) -> (String, usize) {
    let seconds = 20 + (i * 37) % 280;
    (
        format!("{}:{:02}", seconds / 60, seconds % 60),
        seconds * 3 / 2,
    )
}

/// The view as wide as its card and as tall as the room left in it, which
/// reaches the page's foot.
fn fill_card(b: &mut Builder, node: NodeId) {
    let props = b.tree.props(node);
    b.tree.set_props(
        node,
        Props {
            min: Size::ZERO,
            max: Size::INFINITE,
            flex: 1.0,
            align: Some((Align::Stretch, Align::Stretch)),
            ..props
        },
    );
}

pub(super) fn long(b: &mut Builder, page: NodeId) -> Result<()> {
    // The cards reach the page's foot.
    let row = side_by_side(b, page);
    let props = b.tree.props(row);
    b.tree.set_props(row, Props { flex: 1.0, ..props });
    let card = b.card(
        row,
        tr("A list of clips"),
        Some(tr(
            "Scroll, or use the Up and Down arrows, Page Up, Page Down, Home and End.",
        )),
        1.0,
    )?;
    // With none, the list's place shows the empty state instead (`02` §7).
    let none = Checkbox::new(b.cx, b.tree, tr("No clips"))?;
    b.live(card, none.clone());
    let place = b.tree.add(Kind::Overlay, Props::default());
    b.tree.append(card, place);
    fill_card(b, place);
    let cx = Rc::clone(b.cx);
    let clips = VirtualList::rows(
        b.cx,
        b.tree,
        tr("Clips"),
        ROW_TWO_LINES,
        ROWS,
        // A clip's icon (not a play button: the row has one action, its
        // chevron's).
        move |tree| {
            SettingRow::new(
                &cx,
                tree,
                Some(Icon::Video),
                "",
                Some(""),
                Trailing::Chevron,
            )
        },
        |row: &SettingRow, i| {
            let (length, size) = clip(i);
            row.set_text(
                &trf("Clip {}", &[&(i + 1)]),
                Some(&trf("{} · {} MB", &[&length, &size])),
            )
        },
    )?;
    let node = clips.node();
    b.live(place, clips.clone());
    fill_card(b, node);
    let empty = EmptyState::new(
        b.cx,
        b.tree,
        Icon::Video,
        tr("No clips yet: the ones you save show here."),
        tr("Record a clip"),
    )?;
    let empty_node = empty.node();
    b.live(place, empty);
    let props = b.tree.props(empty_node);
    b.tree.set_props(
        empty_node,
        Props {
            align: Some((Align::Center, Align::Center)),
            ..props
        },
    );
    // Out of the tree until the box is ticked.
    b.tree.detach(empty_node);
    let cx = Rc::clone(b.cx);
    none.on_change(move |state| {
        let empty = state == Checked::On;
        clips.set_count(if empty { 0 } else { ROWS });
        cx.change_tree(move |tree| {
            if empty {
                tree.append(place, empty_node);
            } else {
                tree.detach(empty_node);
            }
        });
    });

    let card = b.card(
        row,
        tr("A grid of icons"),
        Some(tr(
            "Scroll, or use all four arrow keys, Page Up, Page Down, Home and End.",
        )),
        1.0,
    )?;
    let cx = Rc::clone(b.cx);
    let icons = VirtualList::grid(
        b.cx,
        b.tree,
        tr("Icons"),
        Size::new(BUTTON_LARGE, BUTTON_LARGE),
        space::SCALE[2],
        ROWS,
        move |tree| Ok(IconButton::new(&cx, tree, Icon::Play, "", Variant::Ghost)?.large()),
        // Named by its place, as the list's rows are (an icon's file name,
        // "circle-exclamation-point", is no word in either language).
        |cell: &Button, i| {
            cell.set_icon(Icon::ALL[i % Icon::ALL.len()])?;
            cell.set_label(&trf("Icon {}", &[&(i + 1)]))
        },
    )?;
    let node = icons.node();
    b.live(card, icons);
    fill_card(b, node);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clips_are_made_up_the_same_each_time() {
        assert_eq!(clip(0), ("0:20".to_owned(), 30));
        assert_eq!(clip(1), ("0:57".to_owned(), 85));
        assert_eq!(clip(299), clip(299));
    }
}
