//! The Aesthetics page (`04` S7): one preview of a small desktop at its
//! top, kept in view ([`super::bar_preview`]), and its sections, each
//! named on the rail beside the preview (`02` §8). The kits come first
//! ([`super::aesthetics_kits`]).
//!
//! Its Taskbar section starts with the VANTA bar's switch (`04` S1.1,
//! [`super::bar`]): on, VANTA's own bar takes the Windows taskbar's place
//! on every screen; off, Windows' taskbar is left as it is; then the
//! bar's own switches for its Search, Task View and Widgets buttons (`04`
//! S1.6, [`super::bar_system`]); the bar's layout, the edit mode for its
//! own, floating, top or bottom (`04` S1.7, [`super::bar_layout`]); then
//! its look ([`super::aesthetics_look`]). Each group under a title.

use std::cell::RefCell;
use std::rc::{Rc, Weak};
use vanta_core::conflicts::Feature;

use vanta_ui::layout::{Align, Kind, Props, Stack};
use vanta_ui::text::Style;
use vanta_ui::tokens::{space, TEXT_PRIMARY};
use vanta_ui::view::Builder;
use vanta_ui::widgets::button::{Button as PushButton, Variant};
use vanta_ui::widgets::choice::Toggle;
use vanta_ui::widgets::frame::{SettingGroup, SettingRow, Trailing};
use vanta_ui::widgets::label::Label;
use vanta_ui::widgets::pick::Segmented;
use vanta_ui::widgets::select::Select;
use vanta_ui::widgets::stage::PreviewStage;
use vanta_ui::widgets::Widget;
use windows::core::Result;

use super::bar_layout::{Layout, Preset, Way};
use super::options::Index;
use super::page::Frame;
use super::pages;
use super::settings::{Content, Making, Spot};
use crate::i18n::{arabic, tr};

/// What the switch does.
const CAPTION: &str =
    "VANTA's own taskbar in place of Windows', on every screen. Off, Windows' taskbar is left as it is.";

/// The same on Windows 10, where the bar cannot reach what is in the tray.
const CAPTION_10: &str =
    "VANTA's own taskbar in place of Windows', on every screen. On Windows 10 it shows no tray icons, language or Show desktop button.";

/// What the bar's Search, Task View and Widgets switches do.
const BUTTON_CAPTION: &str = "On the VANTA bar while Windows' taskbar settings show it.";

/// The Start button's switch's.
const START_CAPTION: &str = "Without it, the Windows key still opens Start.";

/// The Widgets switch's caption while a policy turns Windows' widgets off.
const WIDGETS_BARRED: &str = "Your organisation's policy turns Windows' widgets off on this PC.";

/// What the layout's choice does.
const LAYOUT_CAPTION: &str = "Where the bar's buttons and apps go.";

/// What the edit mode is for.
const EDIT_CAPTION: &str =
    "With the Custom layout, drag the bar's buttons and apps between its start, centre and end.";

/// What floating does.
const FLOATING_CAPTION: &str = "Away from the screen's edge, its corners rounded.";

/// What the notification area's icons may do.
const TRAY_CAPTION: &str =
    "Every icon beside the clock, or the hidden ones behind an arrow as Windows has them.";

/// Where Position puts the bar.
const POSITION_CAPTION: &str = "Along the screen's bottom or top edge.";

/// Its direction's.
const DIRECTION_CAPTION: &str =
    "Where Start and the clock stand. Windows' own taskbar follows Windows' language.";

/// One of the bar's buttons with a switch of its own.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Button {
    Start,
    Search,
    TaskView,
    Widgets,
}

/// Saves the bar's switch for `which`; the bar follows.
fn set_button(which: Button, on: bool) {
    let Some(dir) = vanta_core::paths::data_dir() else {
        return;
    };
    let mut s = vanta_core::settings::load_settings(&dir);
    match which {
        Button::Start => s.bar_start = on,
        Button::Search => s.bar_search = on,
        Button::TaskView => s.bar_task_view = on,
        Button::Widgets => s.bar_widgets = on,
    }
    if let Err(e) = vanta_core::settings::persist_settings(&dir, &s) {
        super::toasts::unsaved("aesthetics", &e);
    }
    super::bar_system::switched();
}

/// Saves a change of the bar's notification area; the bar follows.
fn set_tray(change: impl FnOnce(&mut vanta_core::settings::Settings)) {
    let Some(dir) = vanta_core::paths::data_dir() else {
        return;
    };
    let mut s = vanta_core::settings::load_settings(&dir);
    change(&mut s);
    if let Err(e) = vanta_core::settings::persist_settings(&dir, &s) {
        super::toasts::unsaved("aesthetics", &e);
    }
    super::bar_system::switched();
}

/// The bar's hidden icons stay behind an arrow, or every icon stands on
/// the bar; the page's control follows.
pub fn tray_behind_an_arrow(arrow: bool) {
    set_tray(|s| s.bar_tray_arrow = arrow);
    shown_again();
}

/// Saves a change of the bar's layout; the bars, the preview and the rows
/// that are live only while the bar floats follow.
fn set_layout(change: impl FnOnce(&mut vanta_core::settings::Settings)) {
    let Some(dir) = vanta_core::paths::data_dir() else {
        return;
    };
    let mut s = vanta_core::settings::load_settings(&dir);
    change(&mut s);
    if let Err(e) = vanta_core::settings::persist_settings(&dir, &s) {
        super::toasts::unsaved("aesthetics", &e);
    }
    super::bar::relayout();
    super::aesthetics_look::shown_again();
    super::aesthetics_kits::chosen_again();
    super::conflicts::changed();
}

/// The bar's layout's controls, set again when a kit changes it.
struct Laid {
    preset: Select,
    floating: Toggle,
    place: Segmented,
    tray: Segmented,
}

thread_local! {
    /// Them while the page shows (its view keeps them).
    static LAID: RefCell<Weak<Laid>> = RefCell::default();
}

/// The bar's layout's controls show the saved layout again.
pub fn shown_again() {
    let (Some(laid), Some(dir)) = (
        LAID.with(|l| l.borrow().upgrade()),
        vanta_core::paths::data_dir(),
    ) else {
        return;
    };
    let saved = vanta_core::settings::load_settings(&dir);
    let layout = Layout::from_settings(&saved);
    let done = laid
        .preset
        .set_chosen(Preset::ALL.into_iter().position(|p| p == layout.preset))
        .and_then(|()| laid.floating.set_on(layout.floating))
        .and_then(|()| laid.place.select(usize::from(layout.top)))
        .and_then(|()| laid.tray.select(usize::from(saved.bar_tray_arrow)));
    if let Err(e) = done {
        crate::log::error("aesthetics", &e);
    }
}

/// The layout presets' names, as the select shows them.
fn preset_name(p: Preset) -> &'static str {
    match p {
        Preset::Windows => "Windows",
        Preset::Centred => "Centred",
        Preset::Split => "Split",
        Preset::Custom => "Custom",
    }
}

/// The edit button's words: what pressing it does now.
fn edit_label() -> &'static str {
    if super::bar::editing() {
        "Done"
    } else {
        "Edit layout"
    }
}

/// The look the page's preview shows, while the page is built (tests).
#[cfg(windows)]
pub fn preview_look() -> Option<vanta_core::bar_look::BarLook> {
    super::aesthetics_look::preview_look()
}

/// The page's preview of the bar, while the page is built (tests).
#[cfg(windows)]
pub fn preview() -> Option<super::bar_preview::Preview> {
    super::aesthetics_look::preview()
}

/// The page's sections, in the rail's order: each a name and what builds
/// it into the page's groups.
type Section = (
    &'static str,
    fn(&mut Builder, &Frame, &PreviewStage, usize, &mut Index<Spot>) -> Result<()>,
);

const SECTIONS: [Section; 8] = [
    ("Kits", |b, frame, _, page, index| {
        super::aesthetics_kits::build(b, frame, page, index)
    }),
    ("Taskbar", taskbar),
    ("Clock", |b, frame, _, page, index| {
        super::aesthetics_clock::build(b, frame, page, index)
    }),
    ("Weather", |b, frame, _, page, index| {
        super::aesthetics_weather::build(b, frame, page, index)
    }),
    ("App windows", |b, frame, _, page, index| {
        super::aesthetics_windows::build(b, frame, page, index)
    }),
    ("Desktop", |b, frame, _, page, index| {
        super::aesthetics_desktop::build(b, frame, page, index)
    }),
    ("Widgets", |b, frame, _, page, index| {
        super::aesthetics_widgets::build(b, frame, page, index)
    }),
    ("Advanced", |b, frame, _, page, index| {
        super::aesthetics_advanced::build(b, frame, page, index)
    }),
];

/// The page's options, for the settings window.
pub fn content() -> Content {
    Rc::new(|b, frames: &Making, index: &mut Index<Spot>| {
        let page = pages::aesthetics();
        let Some(frame) = frames.get(page) else {
            return Ok(());
        };
        let stage = frame.stage(b, tr("Desktop preview"))?;
        let groups = frame.groups();
        let mut marks = Vec::new();
        for (name, build) in SECTIONS {
            let before = b.tree().children(groups).len();
            build(b, frame, &stage, page, index)?;
            // The section starts at the first title it added.
            if let Some(&first) = b.tree().children(groups).get(before) {
                marks.push((tr(name), first));
            }
        }
        frame.rail(b, tr("On this page"), &marks)?;
        Ok(())
    })
}

/// The Taskbar section: the bar's switch, its buttons and layout, then
/// its look.
fn taskbar(
    b: &mut Builder,
    frame: &Frame,
    stage: &PreviewStage,
    page: usize,
    index: &mut Index<Spot>,
) -> Result<()> {
    {
        let cx = Rc::clone(b.cx());
        let column = b.tree().add(
            Kind::Stack(Stack::column().gap(space::SCALE[3])),
            Props {
                align: Some((Align::Stretch, Align::Start)),
                ..Props::default()
            },
        );
        b.tree().append(frame.groups(), column);
        let title = Label::new(&cx, b.tree(), tr("Taskbar"), Style::TITLE, TEXT_PRIMARY).heading();
        b.tree().append(column, title.node());
        b.still(title);
        super::aesthetics_off::note(b, column, super::aesthetics_off::Of::Bar)?;

        let toggle = Toggle::new(&cx, b.tree(), "")?.on(super::bar::on());
        toggle.on_change(|on| {
            let turned = super::App::running().map_or(Ok(()), |app| app.set_bar(on));
            if let Err(e) = turned {
                crate::log::error("aesthetics", &e);
            }
        });
        super::bar::follow(&toggle);
        let control = toggle.node();
        let row = SettingRow::new(
            &cx,
            b.tree(),
            None,
            tr("VANTA bar"),
            Some(tr(if crate::tweaks::is_windows_11() {
                CAPTION
            } else {
                CAPTION_10
            })),
            Trailing::Toggle(toggle),
        )?;
        let row = super::conflicts::row(b, row, Feature::Bar, "Aesthetics", "VANTA bar")?;
        let row_node = row.node();
        let mut rows = vec![row];
        let mut spots = vec![("VANTA bar", row_node, control)];
        // The bar's Search, Task View and Widgets buttons (`04` S1.6).
        let saved = vanta_core::paths::data_dir()
            .map(|dir| vanta_core::settings::load_settings(&dir))
            .unwrap_or_default();
        // Widgets as Windows' settings have them: none on Windows 10, greyed
        // out while a policy turns them off.
        let widgets = vanta_shell::status::widgets_allowed();
        for (name, on, which) in [
            ("Start button", saved.bar_start, Button::Start),
            ("Search", saved.bar_search, Button::Search),
            ("Task view", saved.bar_task_view, Button::TaskView),
            ("Windows' widgets", saved.bar_widgets, Button::Widgets),
        ] {
            let barred = which == Button::Widgets && widgets == Some(false);
            if which == Button::Widgets && widgets.is_none() {
                continue;
            }
            let toggle = Toggle::new(&cx, b.tree(), "")?.on(on);
            toggle.on_change(move |on| set_button(which, on));
            if barred {
                toggle.set_enabled(false)?;
            }
            let control = toggle.node();
            let caption = match which {
                _ if barred => WIDGETS_BARRED,
                Button::Start => START_CAPTION,
                _ => BUTTON_CAPTION,
            };
            let row = SettingRow::new(
                &cx,
                b.tree(),
                None,
                tr(name),
                Some(tr(caption)),
                Trailing::Toggle(toggle),
            )?;
            spots.push((name, row.node(), control));
            rows.push(row);
        }
        // The notification area's icons: all of them on the bar, or as
        // Windows' taskbar has them.
        let tray = Segmented::new(
            &cx,
            b.tree(),
            tr("Tray icons"),
            &[tr("Side by side"), tr("Behind an arrow")],
            usize::from(saved.bar_tray_arrow),
        )?;
        tray.on_change(|i| set_tray(|s| s.bar_tray_arrow = i == 1));
        let tray_size = Segmented::new(
            &cx,
            b.tree(),
            tr("Tray icon size"),
            &[tr("Small"), tr("Large")],
            usize::from(saved.bar_tray_large),
        )?;
        tray_size.on_change(|i| set_tray(|s| s.bar_tray_large = i == 1));
        for (name, caption, control) in [
            ("Tray icons", Some(TRAY_CAPTION), &tray),
            ("Tray icon size", None, &tray_size),
        ] {
            let trailing = Trailing::Control(control.node());
            let row = SettingRow::new(&cx, b.tree(), None, tr(name), caption.map(tr), trailing)?
                .wrap(b.tree());
            spots.push((name, row.node(), control.node()));
            rows.push(row);
        }
        // The bar's layout (`04` S1.7).
        let layout = Layout::from_settings(&saved);
        let names: Vec<String> = Preset::ALL
            .into_iter()
            .map(|p| tr(preset_name(p)).to_owned())
            .collect();
        let chosen = Preset::ALL.into_iter().position(|p| p == layout.preset);
        let layer = b.layer().clone();
        let select = Select::new(&cx, &layer, b.tree(), tr("Layout"), &names, chosen)?;
        let edit = PushButton::new(&cx, b.tree(), tr(edit_label()), Variant::Secondary)?
            .describe(tr(EDIT_CAPTION));
        edit.set_enabled(super::bar::editable())?;
        // The edit mode's button follows it, wherever it ends, and the bar:
        // live while the bar is on with the custom layout.
        super::bar::on_edit({
            let edit = edit.downgrade();
            move || {
                let Some(edit) = edit.upgrade() else {
                    return false;
                };
                if let Err(e) = edit
                    .set_label(tr(edit_label()))
                    .and_then(|()| edit.set_enabled(super::bar::editable()))
                {
                    crate::log::error("aesthetics", &e);
                }
                true
            }
        });
        select.on_change(move |i| {
            let preset = Preset::ALL[i.min(Preset::ALL.len() - 1)];
            if preset != Preset::Custom {
                super::bar::edit(false);
            }
            set_layout(|s| s.bar_layout = preset.name().to_owned());
        });
        edit.on_invoke(|| super::bar::edit(!super::bar::editing()));
        let floating = Toggle::new(&cx, b.tree(), "")?.on(layout.floating);
        floating.on_change(|on| set_layout(|s| s.bar_floating = on));
        let place = Segmented::new(
            &cx,
            b.tree(),
            tr("Position"),
            &[tr("Bottom"), tr("Top")],
            usize::from(layout.top),
        )?;
        place.on_change(|i| {
            set_layout(|s| s.bar_edge = if i == 1 { "top" } else { "bottom" }.to_owned());
        });
        let way = Segmented::new(
            &cx,
            b.tree(),
            tr("Direction"),
            &[
                tr("Follow Windows"),
                tr("Left to right"),
                tr("Right to left"),
            ],
            Way::ALL
                .into_iter()
                .position(|w| w == layout.way)
                .unwrap_or(0),
        )?;
        way.on_change(|i| {
            let way = Way::ALL[i.min(Way::ALL.len() - 1)];
            set_layout(|s| s.bar_direction = way.name().to_owned());
        });
        let controls = [
            ("Layout", Some(LAYOUT_CAPTION), select.node()),
            ("Edit layout", Some(EDIT_CAPTION), edit.node()),
            ("Floating", Some(FLOATING_CAPTION), floating.node()),
            ("Position", Some(POSITION_CAPTION), place.node()),
            ("Direction", Some(DIRECTION_CAPTION), way.node()),
        ];
        for (name, caption, control) in controls {
            let trailing = if name == "Floating" {
                Trailing::Toggle(floating.clone())
            } else {
                Trailing::Control(control)
            };
            let row = SettingRow::new(&cx, b.tree(), None, tr(name), caption.map(tr), trailing)?
                .wrap(b.tree());
            let row = if name == "Position" {
                super::conflicts::row(b, row, Feature::BarPosition, "Aesthetics", name)?
            } else {
                row
            };
            spots.push((name, row.node(), control));
            rows.push(row);
        }
        let group = SettingGroup::new(&cx, b.tree(), tr("Taskbar"), rows)?;
        b.tree().append(column, group.node());
        b.live(group);
        let laid = Rc::new(Laid {
            preset: select.clone(),
            floating,
            place: place.clone(),
            tray: tray.clone(),
        });
        LAID.with(|l| *l.borrow_mut() = Rc::downgrade(&laid));
        b.keep(laid);
        b.live(select);
        b.live(edit);
        b.live(place);
        b.live(way);
        b.live(tray);
        b.live(tray_size);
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
    }
    super::aesthetics_look::build(b, frame, stage, page, index)
}
