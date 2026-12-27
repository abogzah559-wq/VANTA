//! General's "Diagnostics" (`07` P8): "Export a report", which saves the
//! logs, the settings and the capability table in one file without the
//! person's names or folders (`03` F4.3, [`crate::report`]); "Logs", which
//! shows them where they are; and, in test builds, the self-test
//! ([`super::self_test`]).

use std::rc::Rc;

use vanta_ui::layout::{Align, Kind, Props, Stack};
use vanta_ui::text::Style;
use vanta_ui::tokens::{space, TEXT_PRIMARY};
use vanta_ui::view::Builder;
use vanta_ui::widgets::button::{Button, Variant};
use vanta_ui::widgets::frame::{SettingGroup, SettingRow, Trailing};
use vanta_ui::widgets::label::{Label, Value};
use vanta_ui::widgets::Widget;
use windows::core::Result;

use super::options::Index;
use super::page::Frame;
use super::settings::Spot;
use crate::i18n::{arabic, tr};

/// The group: where the sidebar's foot leads.
pub const NAME: &str = "Diagnostics";

/// A row: its name, what it is for, its button's words and what pressing
/// it does.
type Piece = (&'static str, &'static str, &'static str, fn());

/// While VANTA works on the microphone: the blocks of its sound that were
/// not ready in time (`06` M4).
fn blocks(b: &mut Builder) -> Result<Option<(SettingRow, Value)>> {
    if super::microphone_page::now().is_none() {
        return Ok(None);
    }
    let cx = Rc::clone(b.cx());
    let missed = super::microphone_page::missed();
    let says = missed.map_or_else(|| tr("Not in use").to_owned(), |n| n.to_string());
    let value = Value::new(&cx, b.tree(), &says, Style::BODY, TEXT_PRIMARY);
    let row = SettingRow::new(
        &cx,
        b.tree(),
        None,
        tr("Microphone sound that came late"),
        Some(tr("Pieces of 10 ms, since an app began to listen. More than a few: choose another noise engine.")),
        Trailing::Control(value.node()),
    )?;
    Ok(Some((row.fact(&says), value)))
}

/// Builds the group into the General page.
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
    let title = Label::new(&cx, b.tree(), tr(NAME), Style::TITLE, TEXT_PRIMARY).heading();
    b.tree().append(column, title.node());
    b.still(title);

    // Each button says what it does as its row does: its caption, the
    // row's, to assistive technology (as a switch at a row's end).
    let pieces: [Piece; 2] = [
        (
            "Export a report",
            "Saves the logs and settings in one file, without your name or folders.",
            "Export…",
            crate::report::export,
        ),
        (
            "Logs",
            "What VANTA did and what went wrong. They stay on this PC, 2 MB at most.",
            "Open the folder",
            crate::report::show_logs,
        ),
    ];
    let mut rows = Vec::new();
    let mut buttons = Vec::new();
    for (name, about, does, run) in pieces {
        let button = Button::new(&cx, b.tree(), tr(does), Variant::Secondary)?.describe(tr(about));
        button.on_invoke(run);
        let row = SettingRow::new(
            &cx,
            b.tree(),
            None,
            tr(name),
            Some(tr(about)),
            Trailing::Control(button.node()),
        )?
        .wrap(b.tree());
        row.on_invoke(run);
        index.add(
            name,
            arabic(name),
            ("General", arabic("General")),
            Spot {
                page,
                row: row.node(),
                scroll: Some(frame.scroll().clone()),
                control: Some(button.node()),
            },
        );
        rows.push(row);
        buttons.push(button);
    }
    if let Some((row, value)) = blocks(b)? {
        rows.push(row);
        b.still(value);
    }
    let test = if super::self_test::OFFERED {
        Some(super::self_test::row(b, frame, page, index)?)
    } else {
        None
    };
    let from = test.as_ref().map(Widget::node);
    rows.extend(test);
    let group = SettingGroup::new(&cx, b.tree(), tr(NAME), rows)?;
    b.tree().append(column, group.node());
    // The group, by its name: it shows whole, its first button has the
    // keyboard.
    index.add(
        NAME,
        arabic(NAME),
        ("General", arabic("General")),
        Spot {
            page,
            row: group.node(),
            scroll: Some(frame.scroll().clone()),
            control: buttons.first().map(Widget::node),
        },
    );
    b.live(group);
    for button in buttons {
        b.live(button);
    }
    match from {
        Some(from) => super::self_test::build(b, from),
        None => Ok(()),
    }
}
