//! The microphone's meters (`06` M5): what comes in, how far it is turned
//! down, what apps hear; whether they hear it processed, how late, and what
//! it costs.
//!
//! They are read only while the page is seen ([`set_seen`]): VANTA then
//! listens to the microphone itself, as Windows' own sound page does, so
//! that they move before any app listens. What it hears is thrown away.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::time::Duration;

use vanta_audio::chain::{Levels, Stage};
use vanta_audio::level::SILENCE;
use vanta_audio::link::State;
use vanta_ui::layout::{Align, Grid, GridCell, Kind, NodeId, Props, Stack, Track};
use vanta_ui::text::Style;
use vanta_ui::tokens::{space, TEXT_PRIMARY, TEXT_SECONDARY};
use vanta_ui::view::Builder;
use vanta_ui::widgets::choice::Toggle;
use vanta_ui::widgets::frame::Card;
use vanta_ui::widgets::label::{Label, Value};
use vanta_ui::widgets::level::LevelMeter;
use vanta_ui::widgets::status::{Badge, Tone};
use vanta_ui::widgets::{Context, Widget};
use vanta_ui::Ui;
use windows::core::Result;

use super::microphone_knobs::{decibels, number};
use super::microphone_page as page;
use super::microphone_sound::{change, follow, log, Shows};
use crate::i18n::{tr, trf};
use crate::microphone::ear::{Ear, Heard, Needle};
use crate::microphone::sound::Kept;

/// Between two looks at the meters.
const LOOK: Duration = Duration::from_millis(33);
/// The figures change every so many looks: read, not flickered.
const FIGURES: u32 = 5;
/// So many looks without sound: no app listens.
const QUIET: u32 = 12;

/// The lowest level shown, decibels, and the furthest turned down.
const LEAST: f32 = -60.0;
pub(super) const DOWN: f32 = 24.0;

/// The parts of a level's meter: fine, loud, too loud.
pub(super) const PARTS: [(f32, Tone); 3] = [
    (0.0, Tone::Accent),
    (0.9, Tone::Warn),
    (59.0 / 60.0, Tone::Danger),
];

/// Where `level` is on a meter.
pub(super) fn share(level: f32) -> f32 {
    ((level - LEAST) / -LEAST).clamp(0.0, 1.0)
}

/// `level` as a meter says it.
pub(super) fn said(level: f32) -> String {
    if level <= SILENCE + 1.0 {
        tr("Silence").to_owned()
    } else {
        decibels(f64::from(level.round()))
    }
}

/// What is heard now, for every part of the page that shows some of it.
pub(super) struct Now {
    /// None: nothing goes through the effect.
    pub heard: Option<Heard>,
    /// The needles after each stage.
    pub needles: [Needle; vanta_audio::chain::STAGES],
    /// How far each of [`TURNS`] turned it down, falling slowly.
    pub downs: [f32; 5],
    /// The gate, the compressor and the limiter together.
    pub down: f32,
    /// The figures are to be read now.
    pub figures: bool,
}

pub(super) trait Hears {
    fn hear(&self, now: &Now) -> Result<()>;
}

#[derive(Default)]
struct Meters {
    ear: Ear,
    needles: [Needle; vanta_audio::chain::STAGES],
    downs: [f32; 5],
    down: f32,
    /// Looks without sound, and all of them.
    quiet: u32,
    looks: u32,
    last: Option<Heard>,
    hears: Vec<Weak<dyn Hears>>,
}

thread_local! {
    static METERS: RefCell<Meters> = RefCell::default();
    static SEEN: Cell<bool> = const { Cell::new(false) };
    /// A new count ends the looks before.
    static TICKS: Cell<u64> = const { Cell::new(0) };
}

/// The page is made again: nothing of it from before hears any more.
pub(super) fn begin() {
    METERS.with(|m| m.borrow_mut().hears.clear());
}

pub(super) fn hears<T: Hears + 'static>(b: &mut Builder, part: Rc<T>) {
    let hears: Rc<dyn Hears> = part.clone();
    METERS.with(|m| m.borrow_mut().hears.push(Rc::downgrade(&hears)));
    b.keep(part);
}

/// Whether the page is seen: the window shown, not minimized, the page
/// chosen.
pub fn set_seen(seen: bool) {
    if SEEN.replace(seen) != seen {
        run_again();
    }
}

/// The meters run if the page is seen and the effect is on; else they stop,
/// and VANTA no longer listens.
pub(super) fn run_again() {
    let runs = SEEN.get() && page::now().is_some();
    page::listen(runs);
    let count = TICKS.get() + 1;
    TICKS.set(count);
    if runs {
        look(count);
    } else {
        METERS.with(|m| {
            let hears = std::mem::take(&mut m.borrow_mut().hears);
            *m.borrow_mut() = Meters {
                hears,
                ..Meters::default()
            };
        });
    }
}

/// Reads the meters, and again after [`LOOK`].
fn look(count: u64) {
    page::follow_format();
    let now = METERS.with(|m| m.borrow_mut().next());
    let parts: Vec<_> =
        METERS.with(|m| m.borrow().hears.iter().filter_map(Weak::upgrade).collect());
    for part in parts {
        if let Err(e) = part.hear(&now) {
            log(&e);
        }
    }
    let Some(ui) = Ui::current() else {
        return;
    };
    let _ = ui.after(LOOK, move || {
        if TICKS.get() == count {
            look(count);
        }
    });
}

/// The ear the meters hear with, and the way to the effect; none: nothing
/// goes through it.
pub(super) fn with_ear<T>(f: impl FnOnce(&mut Ear, &vanta_audio::link::Page) -> T) -> Option<T> {
    METERS.with(|m| {
        let ear = &mut m.borrow_mut().ear;
        page::desk(|desk| desk.page(|p| f(ear, p)))?
    })
}

/// The stages that turn a sound down, and how far they did.
pub(super) const TURNS: [Stage; 5] = [
    Stage::Clicks,
    Stage::Gate,
    Stage::Soft,
    Stage::Compressor,
    Stage::Out,
];

/// Of silence there is nothing to turn down, though the gate is shut.
fn turned_down(l: &Levels) -> [f32; 5] {
    if l.peaks[Stage::In as usize] <= SILENCE + 1.0 {
        return [0.0; 5];
    }
    [l.clicks, l.gate, l.soft, l.compressor, l.limiter]
}

impl Meters {
    fn next(&mut self) -> Now {
        let ear = &mut self.ear;
        let came = page::desk(|desk| desk.page(|p| ear.hear(p)).flatten()).flatten();
        self.quiet = if came.is_some() { 0 } else { self.quiet + 1 };
        if came.is_some() {
            self.last = came;
        } else if self.quiet >= QUIET {
            self.last = None;
        }
        let secs = LOOK.as_secs_f32();
        let silent = Levels::default();
        let levels = came.as_ref().map_or(&silent, |h| &h.levels);
        for (needle, peak) in self.needles.iter_mut().zip(levels.peaks) {
            needle.go(peak, secs);
        }
        let turns = turned_down(levels);
        let fall = |down: &mut f32, to: f32| *down = to.max(*down - 60.0 * secs).max(0.0);
        for (down, to) in self.downs.iter_mut().zip(turns) {
            fall(down, to);
        }
        fall(&mut self.down, turns[1] + turns[3] + turns[4]);
        self.looks = self.looks.wrapping_add(1);
        Now {
            heard: self.last,
            needles: self.needles,
            downs: self.downs,
            down: self.down,
            figures: self.looks.is_multiple_of(FIGURES),
        }
    }
}

/// How the microphone reaches apps now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum How {
    Processed,
    Raw,
    Muted,
    /// No sound goes through: nobody listens.
    Rests,
}

impl How {
    const ALL: [(How, &'static str, Tone); 4] = [
        (How::Processed, "Processed", Tone::Ok),
        (How::Raw, "Raw", Tone::Warn),
        (How::Muted, "Muted", Tone::Danger),
        (How::Rests, "Not in use", Tone::Neutral),
    ];

    /// `unfit`: what comes is of a kind that is only handed on, and no
    /// meter moves with it.
    fn of(muted: bool, unfit: bool, heard: Option<&Heard>) -> How {
        match heard {
            _ if muted => How::Muted,
            _ if unfit => How::Raw,
            None => How::Rests,
            Some(h) if h.state == State::Processed => How::Processed,
            Some(_) => How::Raw,
        }
    }
}

/// How late the sound is and what it costs, in words.
fn facts(heard: Option<&Heard>) -> String {
    let Some(h) = heard else {
        return tr("Nothing goes through it now.").to_owned();
    };
    let ms = format!("{:.0}", h.delay * 1000.0);
    let cost = format!("{:.1}", h.cost * 100.0);
    let mut all = vec![trf("{} ms later", &[&ms]), trf("{}% of a core", &[&cost])];
    if h.levels.loudness > SILENCE + 1.0 {
        let lufs = number(f64::from(h.levels.loudness.round()), 0);
        all.push(trf("{} LUFS", &[&lufs]));
    }
    all.join(" · ")
}

/// The widths of what comes in, what is turned down and what apps hear.
const WIDTHS: [f32; 3] = [5.0, 4.0, 5.0];

/// A meter with its name and its figure over it.
struct Column {
    meter: LevelMeter,
    figure: Value,
}

struct Strip {
    cx: Rc<Context>,
    badges: Vec<(How, Badge)>,
    holder: NodeId,
    how: Cell<How>,
    facts: Value,
    bypass: Toggle,
    comes: Column,
    down: Column,
    goes: Column,
}

impl Strip {
    fn set_how(&self, how: How) {
        if self.how.replace(how) == how {
            return;
        }
        let holder = self.holder;
        let shown = self.badges.iter().find(|(h, _)| *h == how);
        let Some(node) = shown.map(|(_, b)| b.node()) else {
            return;
        };
        self.cx.change_tree(move |tree| {
            for old in tree.children(holder).to_vec() {
                tree.detach(old);
            }
            tree.append(holder, node);
        });
    }
}

impl Shows for Strip {
    fn show(&self, kept: &Kept) -> Result<()> {
        self.bypass.set_on(!kept.sound.on)
    }
}

impl Hears for Strip {
    fn hear(&self, now: &Now) -> Result<()> {
        let unfit = page::unfit().is_some();
        self.set_how(How::of(page::muted(), unfit, now.heard.as_ref()));
        let ends = [
            (&self.comes, now.needles[Stage::In as usize]),
            (&self.goes, now.needles[Stage::Out as usize]),
        ];
        for (column, needle) in ends {
            let mark = share(needle.mark);
            let mark = (mark > 0.0).then_some(mark);
            let text = said(needle.mark);
            column.meter.set(share(needle.at), mark, &text)?;
            if now.figures {
                column.figure.set_text(&text)?;
            }
        }
        let down = decibels(f64::from(now.down.round()));
        self.down.meter.set(now.down / DOWN, None, &down)?;
        if now.figures {
            self.down.figure.set_text(&down)?;
            self.facts.set_text(&facts(now.heard.as_ref()))?;
        }
        Ok(())
    }
}

fn column(
    b: &mut Builder,
    name: &str,
    make: impl FnOnce(&Rc<Context>, &mut vanta_ui::layout::Tree) -> Result<LevelMeter>,
) -> Result<(NodeId, Column)> {
    let cx = Rc::clone(b.cx());
    let column = b.tree().add(
        Kind::Stack(Stack::column().gap(space::SCALE[2])),
        Props::default(),
    );
    let line = b.tree().add(
        Kind::Stack(Stack::row().gap(space::SCALE[2]).align(Align::Center)),
        Props::default(),
    );
    let label = Label::new(&cx, b.tree(), name, Style::CAPTION, TEXT_SECONDARY).unread();
    let figure = Value::new(&cx, b.tree(), "", Style::BODY_STRONG.number(), TEXT_PRIMARY)
        .at_end()
        .unread();
    let wide = b.tree().props(figure.node());
    b.tree()
        .set_props(figure.node(), Props { flex: 1.0, ..wide });
    let meter = make(&cx, b.tree())?;
    b.tree().append(line, label.node());
    b.tree().append(line, figure.node());
    b.tree().append(column, line);
    b.tree().append(column, meter.node());
    b.still(label);
    b.still(figure.clone());
    b.still(meter.clone());
    Ok((column, Column { meter, figure }))
}

/// The strip at the page's top, in `parent`.
pub(super) fn build(b: &mut Builder, parent: NodeId) -> Result<()> {
    let cx = Rc::clone(b.cx());
    let card = Card::new(&cx, b.tree(), space::SCALE[5])?;
    b.tree().append(parent, card.node());
    b.still(card.clone());

    let head = b.tree().add(
        Kind::Stack(Stack::row().gap(space::SCALE[3]).align(Align::Center)),
        Props::default(),
    );
    b.tree().append(card.content(), head);
    let holder = b.tree().add(Kind::Stack(Stack::row()), Props::default());
    let badges = How::ALL
        .iter()
        .map(|(how, text, tone)| {
            let badge = Badge::new(&cx, b.tree(), tr(text), *tone)?;
            b.still(badge.clone());
            Ok((*how, badge))
        })
        .collect::<Result<Vec<_>>>()?;
    let rests = badges.iter().find(|(h, _)| *h == How::Rests);
    if let Some(node) = rests.map(|(_, b)| b.node()) {
        b.tree().append(holder, node);
    }
    let first = facts(None);
    let said = Value::new(&cx, b.tree(), &first, Style::CAPTION, TEXT_SECONDARY);
    let wide = b.tree().props(said.node());
    b.tree().set_props(said.node(), Props { flex: 1.0, ..wide });
    b.still(said.clone());
    let name = Label::new(&cx, b.tree(), tr("Bypass"), Style::BODY, TEXT_PRIMARY).unread();
    let bypass = Toggle::new(&cx, b.tree(), "")?.named(tr("Bypass"));
    bypass.set_description(tr(
        "Apps hear the microphone as it comes, until you turn this off.",
    ));
    bypass.on_change(|on| change(|k| k.sound.on = !on));
    for node in [holder, said.node(), name.node(), bypass.node()] {
        b.tree().append(head, node);
    }
    b.still(name);
    b.tip(
        bypass.node(),
        tr("Apps hear the microphone as it comes, until you turn this off."),
    );
    b.live(bypass.clone());

    let grid = b.tree().add(
        Kind::Grid(Grid::new(WIDTHS.map(Track::Flex).to_vec()).gaps(space::SCALE[5], 0.0)),
        Props::default(),
    );
    b.tree().append(card.content(), grid);
    let figures = || {
        [-60.0f32, -36.0, -24.0, -12.0, 0.0]
            .map(|db| (share(db), number(db.into(), 0)))
            .to_vec()
    };
    let level = |name: &'static str| {
        move |cx: &Rc<Context>, tree: &mut vanta_ui::layout::Tree| {
            Ok(LevelMeter::new(cx, tree, tr(name), 12.0, &PARTS)?.figures(tree, figures()))
        }
    };
    let (left, comes) = column(b, tr("Microphone"), level("What comes in"))?;
    let (middle, down) = column(b, tr("Turned down"), |cx, tree| {
        let figures = [0.0f32, 12.0, 24.0]
            .map(|db| (db / DOWN, number(db.into(), 0)))
            .to_vec();
        let parts = [(0.0, Tone::Info)];
        Ok(LevelMeter::new(cx, tree, tr("Turned down"), 12.0, &parts)?
            .from_end()
            .figures(tree, figures))
    })?;
    let (right, goes) = column(b, tr("Apps hear"), level("What apps hear"))?;
    for (i, node) in [left, middle, right].into_iter().enumerate() {
        let props = b.tree().props(node);
        let cell = GridCell::at(0, i);
        b.tree().set_props(node, Props { cell, ..props });
        b.tree().append(grid, node);
    }
    let strip = Rc::new(Strip {
        cx,
        badges,
        holder,
        how: Cell::new(How::Rests),
        facts: said,
        bypass,
        comes,
        down,
        goes,
    });
    hears(b, Rc::clone(&strip));
    follow(b, strip)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_level_stands_on_its_meter() {
        assert_eq!(share(-60.0), 0.0);
        assert_eq!(share(-30.0), 0.5);
        assert_eq!(share(0.0), 1.0);
        assert_eq!(share(SILENCE), 0.0);
        assert_eq!(share(3.0), 1.0);
    }

    /// How far it is turned down lost the end of its word in Arabic, beside
    /// another column.
    #[test]
    fn each_figure_has_room_beside_its_name() {
        use vanta_ui::text::{Para, Text};
        let text = Text::new().unwrap();
        let wide = |words: &str, style| {
            let para = Para::new(super::super::direction()).single_line();
            text.measure(words, style, para, f32::INFINITY).unwrap().w
        };
        let room = super::super::tokens::COLUMN_MIN - 2.0 * space::SCALE[5];
        let share = (room - 2.0 * space::SCALE[5]) / WIDTHS.iter().sum::<f32>();
        for language in ["ar", "en"] {
            crate::i18n::set_language(language);
            let columns = [
                ("Microphone", said(-59.0)),
                ("Turned down", decibels(24.0)),
                ("Apps hear", said(-59.0)),
            ];
            for ((name, figure), width) in columns.into_iter().zip(WIDTHS) {
                let name = wide(tr(name), Style::CAPTION);
                let figure = wide(&figure, Style::BODY_STRONG.number());
                let needs = name + space::SCALE[2] + figure;
                let has = share * width;
                assert!(needs <= has, "{language}: {needs} in {has}");
            }
        }
    }

    #[test]
    fn silence_is_not_turned_down() {
        let mut levels = Levels {
            gate: 75.0,
            ..Levels::default()
        };
        assert_eq!(turned_down(&levels), [0.0; 5]);
        levels.peaks[Stage::In as usize] = -50.0;
        assert_eq!(turned_down(&levels)[1], 75.0);
    }

    #[test]
    fn the_pill_says_how_apps_hear_it() {
        let heard = |state| Heard {
            levels: Levels::default(),
            before: [0.0; vanta_audio::spectrum::POINTS],
            after: [0.0; vanta_audio::spectrum::POINTS],
            state,
            delay: 0.0115,
            cost: 0.004,
            missed: 0,
        };
        let processed = heard(State::Processed);
        let of = |muted, heard: Option<&Heard>| How::of(muted, false, heard);
        assert_eq!(of(false, None), How::Rests);
        assert_eq!(of(false, Some(&processed)), How::Processed);
        assert_eq!(of(false, Some(&heard(State::Raw))), How::Raw);
        assert_eq!(of(true, Some(&processed)), How::Muted);
        // A format VANTA hands on was "Not in use" while apps heard it.
        assert_eq!(How::of(false, true, None), How::Raw);
        assert_eq!(How::of(true, true, None), How::Muted);
        assert_eq!(facts(Some(&processed)), "12 ms later · 0.4% of a core");
    }
}
