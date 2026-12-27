//! The options before an install, in a sheet over the window: where VANTA
//! goes and for whom, which of its parts, and how it starts. Each choice is
//! taken as it is made; closing the sheet is all there is to do. Over a
//! VANTA that is there its folder and whom it is for stay as they are.

use std::cell::Cell;
use std::rc::Rc;

use vanta::home::health_clean::bytes;
use vanta::i18n::{tr, trf};
use vanta_ui::icon::Icon;
use vanta_ui::layout::{Align, Kind, NodeId, Props, Stack};
use vanta_ui::text::Style;
use vanta_ui::tokens::{space, TEXT_PRIMARY, TEXT_SECONDARY};
use vanta_ui::view::Builder;
use vanta_ui::widgets::button::{Button, IconButton, Variant};
use vanta_ui::widgets::choice::Toggle;
use vanta_ui::widgets::dialog::Sheet;
use vanta_ui::widgets::frame::{SettingGroup, SettingRow, Trailing};
use vanta_ui::widgets::label::Label;
use vanta_ui::widgets::pick::Segmented;
use vanta_ui::widgets::scroll::ScrollView;
use vanta_ui::widgets::select::Select;
use vanta_ui::widgets::Widget;
use windows::core::Result;

use crate::options::{self, Options};
use crate::window::{current, later, report, Made, Open, SHEET};

/// Opens the sheet over the window.
pub(crate) fn open(open: &Rc<Open>) -> Result<()> {
    put(open, false)
}

/// Makes it, and opens it or lets it stand at once.
fn put(open: &Rc<Open>, stands: bool) -> Result<()> {
    let (made, slot) = (Rc::clone(&open.made), Rc::new(Cell::new(None)));
    let keep = Rc::clone(&slot);
    open.view.part(SHEET, move |b| {
        let (sheet, first) = build(b, &made)?;
        let node = sheet.node();
        keep.set(Some((sheet, first)));
        Ok(node)
    })?;
    if let Some((sheet, first)) = slot.take() {
        if stands {
            sheet.open_still(&open.window, Some(first));
        } else {
            sheet.open(&open.window, Some(first), false);
        }
    }
    Ok(())
}

/// Changes what was chosen.
fn change(f: impl FnOnce(&mut Options)) {
    if let Some(open) = current() {
        f(&mut open.made.options.borrow_mut());
    }
}

/// The sheet and what has the keyboard first.
fn build(b: &mut Builder, made: &Rc<Made>) -> Result<(Sheet, NodeId)> {
    let cx = Rc::clone(b.cx());
    let stretch = || Props::aligned(Align::Stretch, Align::Stretch);
    let content = b.tree().add(
        Kind::Stack(Stack::column().gap(space::SCALE[4])),
        Props {
            flex: 1.0,
            ..stretch()
        },
    );
    let head = b.tree().add(
        Kind::Stack(Stack::row().gap(space::SCALE[2]).align(Align::Center)),
        Props::default(),
    );
    b.tree().append(content, head);
    let title = Label::new(&cx, b.tree(), tr("Options"), Style::TITLE, TEXT_PRIMARY).heading();
    b.tree().set_props(title.node(), Props::flex(1.0));
    b.tree().append(head, title.node());
    b.still(title);
    let close = IconButton::new(&cx, b.tree(), Icon::X, tr("Close"), Variant::Ghost)?;
    b.tree().append(head, close.node());

    let list = b.tree().add(
        Kind::Stack(Stack::column().gap(space::SCALE[4])),
        Props::aligned(Align::Stretch, Align::Start),
    );
    if made.found.is_none() {
        place(b, made, list)?;
    }
    parts(b, made, list)?;
    starts(b, made, list)?;
    let scroll = ScrollView::new(&cx, b.tree(), list, tr("Options"))?;
    b.tree().set_props(scroll.node(), Props::flex(1.0));
    b.tree().append(content, scroll.node());

    let foot = b.tree().add(
        Kind::Stack(Stack::row().gap(space::SCALE[2]).align(Align::Center)),
        Props::aligned(Align::End, Align::Start),
    );
    b.tree().append(content, foot);
    let done = Button::new(&cx, b.tree(), tr("Done"), Variant::Primary)?.large();
    b.tree().append(foot, done.node());

    let layer = b.layer().clone();
    let sheet = Sheet::new(&cx, &layer, b.tree(), content, tr("Options"))?;
    b.floating(sheet.clone());
    let s = sheet.clone();
    close.on_invoke(move || report(s.close()));
    let s = sheet.clone();
    done.on_invoke(move || report(s.close()));
    let first = close.node();
    b.live(close);
    b.live(scroll);
    b.live(done);
    Ok((sheet, first))
}

/// A line over a group.
fn over(b: &mut Builder, at: NodeId, words: &str) -> NodeId {
    let cx = Rc::clone(b.cx());
    let column = b.tree().add(
        Kind::Stack(Stack::column().gap(space::SCALE[2])),
        Props::default(),
    );
    b.tree().append(at, column);
    let label = Label::new(&cx, b.tree(), words, Style::CAPTION, TEXT_SECONDARY).heading();
    b.tree().append(column, label.node());
    b.still(label);
    column
}

/// Shows `rows` as one group under `at`.
fn group(b: &mut Builder, at: NodeId, name: &str, rows: Vec<SettingRow>) -> Result<()> {
    let cx = Rc::clone(b.cx());
    let group = SettingGroup::new(&cx, b.tree(), name, rows)?;
    b.tree().append(at, group.node());
    b.live(group);
    Ok(())
}

/// For whom, and on which drive.
fn place(b: &mut Builder, made: &Rc<Made>, at: NodeId) -> Result<()> {
    let cx = Rc::clone(b.cx());
    let o = made.options.borrow().clone();
    let column = over(b, at, tr("Where it goes"));
    let names = [tr("Everyone"), tr("Only me")];
    let who = Segmented::new(
        &cx,
        b.tree(),
        tr("Install for"),
        &names,
        usize::from(!o.everyone),
    )?;
    who.on_change(|i| {
        // The parts and the drives are others: the sheet is made again.
        later(move |open| {
            open.made.options.borrow_mut().set_everyone(i == 0);
            put(open, true)
        });
    });
    let about = if o.everyone {
        tr("For all accounts. Windows asks for permission once.")
    } else {
        tr("No permission needed, but no games' frame rate, processor temperature or microphone.")
    };
    let first = SettingRow::new(
        &cx,
        b.tree(),
        None,
        tr("Install for"),
        Some(about),
        Trailing::Control(who.node()),
    )?
    .wrap(b.tree());
    let mut rows = vec![first];

    let drives = options::drives(o.everyone);
    let mut select = None;
    if drives.len() > 1 || drives.iter().any(|d| d.dir != o.dir) {
        let names: Vec<String> = drives
            .iter()
            .map(|d| trf("{}: {} free", &[&d.letter, &bytes(d.free)]))
            .collect();
        let chosen = drives.iter().position(|d| d.dir == o.dir);
        let layer = b.layer().clone();
        let s = Select::new(&cx, &layer, b.tree(), tr("Drive"), &names, chosen)?;
        s.on_change(move |i| {
            let Some(dir) = drives.get(i).map(|d| d.dir.clone()) else {
                return;
            };
            later(move |open| {
                open.made.options.borrow_mut().dir = dir;
                put(open, true)
            });
        });
        // A path reads left to right in Arabic too.
        let folder = vanta::home::weather_pop::isolated(&o.dir.display().to_string());
        rows.push(
            SettingRow::new(
                &cx,
                b.tree(),
                None,
                tr("Drive"),
                Some(&folder),
                Trailing::Control(s.node()),
            )?
            .wrap(b.tree()),
        );
        select = Some(s);
    }
    group(b, column, tr("Where it goes"), rows)?;
    b.live(who);
    if let Some(s) = select {
        b.live(s);
    }
    Ok(())
}

/// A switch in a row: what it is, what it does, how it stands, and what it
/// changes.
type Choice = (
    Icon,
    &'static str,
    &'static str,
    fn(&mut Options) -> &mut bool,
);

fn switches(
    b: &mut Builder,
    made: &Rc<Made>,
    at: NodeId,
    name: &str,
    all: &[Choice],
) -> Result<()> {
    let cx = Rc::clone(b.cx());
    let mut now = made.options.borrow().clone();
    let mut rows = Vec::new();
    for &(icon, title, caption, of) in all {
        let toggle = Toggle::new(&cx, b.tree(), "")?.on(*of(&mut now));
        toggle.on_change(move |on| change(|o| *of(o) = on));
        rows.push(
            SettingRow::new(
                &cx,
                b.tree(),
                Some(icon),
                tr(title),
                Some(tr(caption)),
                Trailing::Toggle(toggle),
            )?
            .wrap(b.tree()),
        );
    }
    group(b, at, name, rows)
}

/// Which parts of VANTA.
fn parts(b: &mut Builder, made: &Rc<Made>, at: NodeId) -> Result<()> {
    let everyone = made.options.borrow().everyone;
    let mut all: Vec<Choice> = Vec::new();
    if everyone {
        all.push((
            Icon::Cpu,
            "Processor temperature",
            "Installs PawnIO, a small driver that reads it: Windows gives it to no program.",
            |o| &mut o.driver,
        ));
        all.push((
            Icon::Mic,
            "Microphone",
            "Cleans your voice for every app. Changes a sound setting of Windows once turned on.",
            |o| &mut o.microphone,
        ));
    }
    all.push((
        Icon::Video,
        "Capture",
        "Records games, saves the last moments and takes screenshots.",
        |o| &mut o.capture,
    ));
    let column = over(b, at, tr("What it brings"));
    switches(b, made, column, tr("What it brings"), &all)
}

/// How it starts.
fn starts(b: &mut Builder, made: &Rc<Made>, at: NodeId) -> Result<()> {
    let mut all: Vec<Choice> = vec![
        (
            Icon::Monitor,
            "Desktop shortcut",
            "VANTA is in the Start menu either way.",
            |o| &mut o.desktop_shortcut,
        ),
        (
            Icon::Play,
            "Start with Windows",
            "Its taskbar, overlay and shortcuts are there from sign-in.",
            |o| &mut o.start_with_windows,
        ),
    ];
    if made.found.is_none() {
        all.push((
            Icon::PanelTop,
            "VANTA bar",
            "Takes the place of Windows' taskbar. You can change it back any time.",
            |o| &mut o.taskbar,
        ));
    }
    let column = over(b, at, tr("How it starts"));
    switches(b, made, column, tr("How it starts"), &all)
}
