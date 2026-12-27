//! The Aesthetics page's Advanced section (`04` S7, `01` §9): the
//! experimental Explorer styling. VANTA's engine, loaded into Windows' own
//! Start menu, quick settings, File Explorer and Settings, restyles them
//! ([`crate::shell_mods`]). It is off by default, says in red what it does
//! and what can go wrong, runs under the safety breaker
//! ([`crate::shell_guard`]) and is offered only on the Windows 11 builds
//! the engine was tried on: anywhere else the section says why it is not.

use std::cell::RefCell;
use std::rc::{Rc, Weak};
use std::sync::atomic::{AtomicBool, Ordering};
use vanta_core::conflicts::Feature;

use vanta_ui::layout::{Align, Kind, Props, Stack};
use vanta_ui::text::Style;
use vanta_ui::tokens::{space, TEXT_PRIMARY, TEXT_SECONDARY};
use vanta_ui::view::Builder;
use vanta_ui::widgets::choice::Toggle;
use vanta_ui::widgets::colour::ColorSwatchRow;
use vanta_ui::widgets::frame::{SettingGroup, SettingRow, Trailing};
use vanta_ui::widgets::label::Label;
use vanta_ui::widgets::range::Slider;
use vanta_ui::widgets::select::Select;
use vanta_ui::widgets::status::{Banner, Tone};
use vanta_ui::widgets::Widget;
use windows::core::Result;

use super::aesthetics_look::{number, slider, swatch_at, swatch_colour, swatches};
use super::options::Index;
use super::page::Frame;
use super::settings::Spot;
use crate::glass::TINTS;
use crate::i18n::{arabic, tr, trf};
use crate::shell_guard::Blocked;
use crate::shell_mods::{self, Mods, FILES_THEMES, PANEL_THEMES, SETTINGS_THEMES, START_THEMES};

/// The red line: what the styling does and what can go wrong.
const RED_LINE: &str = "This runs VANTA's code inside Windows' own Start menu, quick settings, File Explorer and Settings to restyle them. A Windows update can break it and make Explorer close; after two such closes in a row VANTA stops it by itself. Off, nothing of VANTA runs inside Windows.";
const SWITCH_CAPTION: &str = "Off by default. Offered only on the Windows builds it was tried on.";
/// The section's switch, by the name it is found under.
const STYLING: &str = "Experimental Explorer styling";
const STOPPED: &str = "Explorer styling was stopped to protect Windows: Explorer closed twice right after it was loaded. Your choices are kept.";
const UNTESTED: &str =
    "Explorer styling isn't offered on this version of Windows (build {}): it hasn't been tried on it.";
const WINDOWS_10: &str = "Explorer styling needs Windows 11.";
const START_CAPTION: &str = "What the menu is laid on, from see-through to solid black";
const PANEL_CAPTION: &str = "The panel that opens from the network and sound icons";
const FILES_CAPTION: &str = "The tabs, the address bar and the buttons under it, as one surface";
const SETTINGS_CAPTION: &str = "What the pages of Windows' Settings are laid on";
const GLASS_CAPTION: &str = "Drawn by Windows itself, so it costs nothing while it shows. One glass for the Start menu, quick settings, File Explorer and Settings.";
const STRENGTH_CAPTION: &str = "How much of the glass's own colour shows";
const DIM_CAPTION: &str = "Keeps words readable over a bright desktop";
const EDGE_CAPTION: &str = "A thin line of light round the glass";

/// The section's controls while it shows.
struct Controls {
    stopped: Banner,
    switch: Toggle,
    looks: Vec<Select>,
    look_rows: Vec<SettingRow>,
    strength: Slider,
    dim: Slider,
    tint: ColorSwatchRow,
    edge: Toggle,
    glass_rows: Vec<SettingRow>,
    column: vanta_ui::layout::NodeId,
    cx: Rc<vanta_ui::widgets::Context>,
}

thread_local! {
    /// The section's controls while it shows (its view keeps them).
    static SHOWN: RefCell<Weak<Controls>> = RefCell::default();
}

/// The looks' lists, in the order of their rows.
const LISTS: [&[(&str, &str)]; 4] = [START_THEMES, PANEL_THEMES, FILES_THEMES, SETTINGS_THEMES];

/// Where `id` is in `list` (Windows' own when it is none of them).
fn at(list: &[(&str, &str)], id: &str) -> usize {
    list.iter().position(|(i, _)| *i == id).unwrap_or(0)
}

/// A look's id, by its row.
fn look_of(m: &Mods, row: usize) -> &str {
    match row {
        0 => &m.start_theme,
        1 => &m.panel_theme,
        2 => &m.files_theme,
        _ => &m.settings_theme,
    }
}

/// Some look is made of the glass.
fn glass_used(m: &Mods) -> bool {
    (0..4).any(|row| look_of(m, row) == "glass")
}

/// Saves `change` to the looks; Explorer and the controls follow.
fn save(change: impl FnOnce(&mut Mods)) {
    let mut m = shell_mods::load();
    change(&mut m);
    shell_mods::set_explorer(&m);
    shown_again();
    super::conflicts::changed();
}

impl Controls {
    /// Shows `m`, and the breaker's state.
    fn show(&self, m: &Mods) -> Result<()> {
        let stopped = crate::shell_guard::tripped();
        let on = m.experimental && !stopped;
        self.switch.set_on(m.experimental)?;
        self.switch.set_enabled(!stopped)?;
        for (row, select) in self.looks.iter().enumerate() {
            select.set_chosen(Some(at(LISTS[row], look_of(m, row))))?;
            select.set_enabled(on)?;
        }
        for row in &self.look_rows {
            row.set_enabled(on)?;
        }
        let glass = on && glass_used(m);
        self.strength.set_value(f64::from(m.glass.strength))?;
        self.strength.set_enabled(glass)?;
        self.dim.set_value(f64::from(m.glass.dim))?;
        self.dim.set_enabled(glass)?;
        self.tint
            .select(swatch_at(TINTS, Some(m.glass.tint), false))?;
        self.tint.set_enabled(glass)?;
        self.edge.set_on(m.glass.edge)?;
        self.edge.set_enabled(glass)?;
        for row in &self.glass_rows {
            row.set_enabled(glass)?;
        }
        // The breaker's note shows only while it holds the styling back.
        let (column, banner) = (self.column, self.stopped.node());
        self.cx.change_tree(move |tree| {
            let shown = tree.children(column).contains(&banner);
            if stopped && !shown {
                tree.insert(column, 2, banner);
            } else if !stopped && shown {
                tree.detach(banner);
            }
        });
        Ok(())
    }
}

/// The breaker switched the styling off, and the controls do not show it
/// yet.
static TRIPPED: AtomicBool = AtomicBool::new(false);

/// Told as the breaker trips, on any thread: the toast it says wakes the
/// app's ([`arrived`]).
pub fn stopped() {
    TRIPPED.store(true, Ordering::Relaxed);
}

/// On the app's thread: the switch and its note show a breaker that
/// tripped.
pub fn arrived() {
    if TRIPPED.swap(false, Ordering::Relaxed) {
        shown_again();
    }
}

/// The controls show the saved looks again.
pub fn shown_again() {
    let Some(c) = SHOWN.with(|s| s.borrow().upgrade()) else {
        return;
    };
    if let Err(e) = c.show(&shell_mods::load()) {
        crate::log::error("aesthetics", &e);
    }
}

/// Why the styling isn't offered here, said in the section.
fn not_offered(why: Blocked) -> String {
    match why {
        Blocked::Windows10 => tr(WINDOWS_10).to_owned(),
        Blocked::UntestedBuild(build) => trf(UNTESTED, &[&build]),
        // The build gate alone is asked: the breaker is shown in the
        // section.
        Blocked::Tripped => String::new(),
    }
}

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
    let title = Label::new(&cx, b.tree(), tr("Advanced"), Style::TITLE, TEXT_PRIMARY).heading();
    b.tree().append(column, title.node());
    b.still(title);
    if let Err(why) = shell_mods::explorer_offered() {
        let note = Label::new(&cx, b.tree(), not_offered(why), Style::BODY, TEXT_SECONDARY);
        b.tree().append(column, note.node());
        // Who asks for the styling (General's row, the search) is brought to
        // why there is none.
        index.add(
            STYLING,
            arabic(STYLING),
            ("Aesthetics", arabic("Aesthetics")),
            Spot {
                page,
                row: note.node(),
                scroll: Some(frame.scroll().clone()),
                control: None,
            },
        );
        b.still(note);
        return Ok(());
    }
    let red = Banner::new(&cx, b.tree(), Tone::Danger, tr(RED_LINE), None)?;
    b.tree().append(column, red.node());
    b.still(red);
    let stopped = Banner::new(
        &cx,
        b.tree(),
        Tone::Danger,
        tr(STOPPED),
        Some(tr("Try again")),
    )?;
    if let Some(again) = stopped.action() {
        again.on_invoke(|| {
            shell_mods::retry_explorer();
            shown_again();
        });
    }
    // The breaker's note: in its place, left out while it holds nothing
    // back (`Controls::show`).
    b.tree().append(column, stopped.node());
    b.live(stopped.clone());

    let m = shell_mods::load();
    let switch = Toggle::new(&cx, b.tree(), "")?.on(m.experimental);
    switch.on_change(|on| save(|m| m.experimental = on));
    let layer = b.layer().clone();
    let mut looks = Vec::new();
    for (row, list) in LISTS.iter().enumerate() {
        let names: Vec<String> = list.iter().map(|(_, n)| tr(n).to_owned()).collect();
        let name = [
            "Start menu",
            "Quick settings",
            "File Explorer",
            "Settings app",
        ][row];
        let select = Select::new(
            &cx,
            &layer,
            b.tree(),
            tr(name),
            &names,
            Some(at(list, look_of(&m, row))),
        )?;
        select.on_change(move |i| {
            let id = LISTS[row].get(i).map_or("", |(id, _)| *id).to_owned();
            save(|m| match row {
                0 => m.start_theme = id,
                1 => m.panel_theme = id,
                2 => m.files_theme = id,
                _ => m.settings_theme = id,
            });
        });
        looks.push(select);
    }
    let strength = slider(b, "Tint strength", &(0..=100), 5.0)?;
    strength.on_settle(|v| save(|m| m.glass.strength = number(v)));
    let dim = slider(b, "Darken", &(0..=100), 5.0)?;
    dim.on_settle(|v| save(|m| m.glass.dim = number(v)));
    let tint = swatches(b, "Tint", TINTS, None)?;
    tint.on_change(|i| {
        if let Some(c) = swatch_colour(TINTS, i, false) {
            save(|m| m.glass.tint = c);
        }
    });
    let edge = Toggle::new(&cx, b.tree(), "")?.on(m.glass.edge);
    edge.on_change(|on| save(|m| m.glass.edge = on));

    let mut spots = Vec::new();
    // The switch and the four looks.
    let mut rows = Vec::new();
    let row = SettingRow::new(
        &cx,
        b.tree(),
        None,
        tr(STYLING),
        Some(tr(SWITCH_CAPTION)),
        Trailing::Toggle(switch.clone()),
    )?;
    let row = super::conflicts::row(b, row, Feature::ExplorerStyling, "Aesthetics", STYLING)?;
    spots.push((STYLING, row.node(), switch.node()));
    rows.push(row);
    let mut look_rows = Vec::new();
    for (name, caption, select) in [
        ("Start menu", START_CAPTION, &looks[0]),
        ("Quick settings", PANEL_CAPTION, &looks[1]),
        ("File Explorer", FILES_CAPTION, &looks[2]),
        ("Settings app", SETTINGS_CAPTION, &looks[3]),
    ] {
        let row = SettingRow::new(
            &cx,
            b.tree(),
            None,
            tr(name),
            Some(tr(caption)),
            Trailing::Control(select.node()),
        )?;
        spots.push((name, row.node(), select.node()));
        look_rows.push(row.clone());
        rows.push(row);
    }
    let group = SettingGroup::new(&cx, b.tree(), tr(STYLING), rows)?;
    b.tree().append(column, group.node());
    b.live(group);
    for select in &looks {
        b.live(select.clone());
    }

    // The glass of the four.
    let about = Label::new(
        &cx,
        b.tree(),
        tr(GLASS_CAPTION),
        Style::BODY,
        TEXT_SECONDARY,
    );
    b.tree().append(column, about.node());
    b.still(about);
    let mut glass_rows = Vec::new();
    for (name, caption, trailing, control) in [
        (
            "Tint strength",
            Some(STRENGTH_CAPTION),
            Trailing::Control(strength.node()),
            strength.node(),
        ),
        (
            "Darken",
            Some(DIM_CAPTION),
            Trailing::Control(dim.node()),
            dim.node(),
        ),
        ("Tint", None, Trailing::Control(tint.node()), tint.node()),
        (
            "Bright edge",
            Some(EDGE_CAPTION),
            Trailing::Toggle(edge.clone()),
            edge.node(),
        ),
    ] {
        let row = SettingRow::new(&cx, b.tree(), None, tr(name), caption.map(tr), trailing)?;
        spots.push((name, row.node(), control));
        glass_rows.push(row);
    }
    let glass = SettingGroup::new(&cx, b.tree(), tr("Glass"), glass_rows.clone())?;
    b.tree().append(column, glass.node());
    b.live(glass);
    b.live(strength.clone());
    b.live(dim.clone());
    b.live(tint.clone());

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
        stopped,
        switch,
        looks,
        look_rows,
        strength,
        dim,
        tint,
        edge,
        glass_rows,
        column,
        cx,
    });
    controls.show(&m)?;
    SHOWN.with(|s| *s.borrow_mut() = Rc::downgrade(&controls));
    b.keep(controls);
    Ok(())
}
