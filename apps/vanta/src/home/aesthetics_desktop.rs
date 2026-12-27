//! The Aesthetics page's Desktop section (`04` S7): 0.1.0's clean desktop,
//! the group the Desktop page also shows ([`super::clean_desktop`]): the
//! icons, the double click, the shortcut arrows and the names under the
//! icons.

use std::rc::Rc;

use vanta_ui::layout::{Align, Kind, Props, Stack};
use vanta_ui::text::Style;
use vanta_ui::tokens::{space, TEXT_PRIMARY};
use vanta_ui::view::Builder;
use vanta_ui::widgets::label::Label;
use vanta_ui::widgets::Widget;
use windows::core::Result;

use super::options::Index;
use super::page::Frame;
use super::settings::Spot;
use crate::i18n::{arabic, tr};

/// Builds the section into the page's groups.
pub fn build(b: &mut Builder, frame: &Frame, page: usize, index: &mut Index<Spot>) -> Result<()> {
    let cx = Rc::clone(b.cx());
    let column = b.tree().add(
        Kind::Stack(Stack::column().gap(space::SCALE[3])),
        Props {
            align: Some((Align::Stretch, Align::Start)),
            ..Props::default()
        },
    );
    b.tree().append(frame.groups(), column);
    let title = Label::new(&cx, b.tree(), tr("Desktop"), Style::TITLE, TEXT_PRIMARY).heading();
    b.tree().append(column, title.node());
    b.still(title);
    for (name, row, control) in super::clean_desktop::build(b, column, "Desktop", false)? {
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
    Ok(())
}
