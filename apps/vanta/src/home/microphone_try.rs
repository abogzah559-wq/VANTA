//! Trying the microphone out (`06` M5): ten seconds of it, raw and as it
//! is processed; hearing oneself as apps do; how loud the room is, and
//! whether something is too loud, with a button that sees to it.
//!
//! The ten seconds are taken as the microphone gives them (the effect
//! hands the sound on untouched for that long) and processed here, by the
//! same chain ([`take`]): another setting is heard on the same words. They stay in
//! memory, as long as the page does.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use vanta_audio::chain::Stage;
use vanta_audio::level::SILENCE;
use vanta_audio::settings::Settings;
use vanta_audio::wav::Wav;
use vanta_ui::input::{Event, Interactive};
use vanta_ui::layout::{Align, Kind, NodeId, Props, Stack, Tree};
use vanta_ui::scene::Scene;
use vanta_ui::tokens::space;
use vanta_ui::view::Builder;
use vanta_ui::widgets::button::{Button, Variant};
use vanta_ui::widgets::choice::Toggle;
use vanta_ui::widgets::frame::{SettingGroup, SettingRow, Trailing};
use vanta_ui::widgets::{Access, Context, Pin, Widget};
use vanta_ui::window::Window;
use windows::core::Result;

use super::microphone_knobs::decibels;
use super::microphone_meters::{hears, Hears, Now};
use super::microphone_page::{self as page, Following, Found};
use super::microphone_sound::{change, follow, kept, log, Shows};
use crate::i18n::{tr, trf, trn};
use crate::microphone::sound::Kept;
use crate::microphone::{library_beside, take};

/// How long is recorded, and what is left out before it: the effect takes
/// a moment to hand the sound on untouched.
const TAKE: Duration = Duration::from_secs(10);
const SKIP: Duration = Duration::from_millis(400);

/// A peak from here on is too loud, decibels; and so many looks later it is
/// no longer said.
const LOUD: f32 = -0.3;
const SAID: u32 = 150;

/// What is done with the take.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Doing {
    Nothing,
    Records,
    /// Raw, or processed.
    Plays(bool),
}

/// What is too loud.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Loud {
    /// The microphone itself, before anything of VANTA's.
    Comes,
    /// The boost.
    Boost,
}

fn loud(peaks: &[f32]) -> Option<Loud> {
    if peaks[Stage::In as usize] >= LOUD {
        Some(Loud::Comes)
    } else if peaks[Stage::Trim as usize] >= LOUD {
        Some(Loud::Boost)
    } else {
        None
    }
}

/// `take` as the effect makes it with `sound`.
fn processed(take: &Wav, sound: Settings) -> Wav {
    let library = std::env::current_exe().map(|exe| library_beside(&exe));
    let sound = Settings { on: true, ..sound };
    take::processed(&library.unwrap_or_default(), take, sound)
}

struct Try {
    cx: Rc<Context>,
    group: SettingGroup,
    row: SettingRow,
    record: Button,
    plays: [Button; 2],
    /// Holds the buttons that play, once there is a take.
    holder: NodeId,
    monitor: Toggle,
    yourself: SettingRow,
    room: SettingRow,
    loud: SettingRow,
    take: RefCell<Option<Arc<Wav>>>,
    doing: Cell<Doing>,
    /// A new count ends what came before.
    turn: Cell<u64>,
    runs: RefCell<Option<Following>>,
    hears: RefCell<Option<Following>>,
    /// So often "Hear yourself" was turned on or off.
    turned: Cell<u64>,
    /// What was too loud, and for how many looks more it is said.
    was: Cell<Option<(Loud, u32)>>,
    since: Cell<u32>,
    /// The noise each of the last seconds.
    noise: RefCell<VecDeque<f32>>,
}

thread_local! {
    /// The page's, while it is there: what a thread tells is for it.
    static TRY: RefCell<std::rc::Weak<Try>> = RefCell::default();
}

/// What the row of "Hear yourself" says.
fn yourself_says(heard: bool) -> &'static str {
    if heard {
        tr("Wear headphones: from speakers, the microphone hears itself.")
    } else {
        unheard()
    }
}

/// Said when Windows plays nothing.
fn unheard() -> &'static str {
    tr("No sound goes to your speakers or headphones now.")
}

fn with(f: impl FnOnce(&Try) -> Result<()>) {
    let shown = TRY.with(|t| t.borrow().upgrade());
    if let Some(Err(e)) = shown.map(|t| f(&t)) {
        log(&e);
    }
}

impl Try {
    fn set(&self, doing: Doing) -> Result<()> {
        self.doing.set(doing);
        self.turn.set(self.turn.get() + 1);
        // What ran before ends.
        drop(self.runs.borrow_mut().take());
        page::hand_on(doing == Doing::Records);
        self.record.set_label(tr(match doing {
            Doing::Records => "Stop",
            _ if self.take.borrow().is_some() => "Record again",
            _ => "Record",
        }))?;
        for (button, raw) in self.plays.iter().zip([true, false]) {
            let name = if raw { "Play raw" } else { "Play processed" };
            let now = doing == Doing::Plays(raw);
            button.set_label(tr(if now { "Stop" } else { name }))?;
            button.set_enabled(doing != Doing::Records)?;
        }
        self.monitor.set_enabled(doing == Doing::Nothing)?;
        let there = self.take.borrow().is_some();
        let (holder, nodes) = (self.holder, [0, 1].map(|i| self.plays[i].node()));
        self.cx.change_tree(move |tree| {
            for node in nodes {
                let shown = tree.parent(node) == Some(holder);
                if there && !shown {
                    tree.append(holder, node);
                } else if !there && shown {
                    tree.detach(node);
                }
            }
        });
        self.say(doing)
    }

    fn say(&self, doing: Doing) -> Result<()> {
        let there = self.take.borrow().is_some();
        let text = match doing {
            Doing::Records => trn(
                "Speak now: {} seconds more…",
                TAKE.as_secs(),
                &[&TAKE.as_secs()],
            ),
            Doing::Plays(true) => tr("This is how the microphone gives it.").to_owned(),
            Doing::Plays(false) => tr("This is what apps hear.").to_owned(),
            Doing::Nothing if there => {
                tr("Change a setting, and play it again: it is processed anew.").to_owned()
            }
            Doing::Nothing => tr("Speak for 10 seconds, then hear the difference.").to_owned(),
        };
        self.row.set_text(tr("Record and compare"), Some(&text))
    }

    fn record(&self) -> Result<()> {
        if self.doing.get() == Doing::Records {
            // What there is of it is told when it ends.
            drop(self.runs.borrow_mut().take());
            return Ok(());
        }
        self.quiet()?;
        self.set(Doing::Records)?;
        let turn = self.turn.get();
        let runs = page::record(SKIP, TAKE, move |take| {
            with(|t| {
                if t.turn.get() != turn {
                    return Ok(());
                }
                let nothing = take.is_none();
                if let Some(take) = take {
                    *t.take.borrow_mut() = Some(Arc::new(take));
                }
                t.set(Doing::Nothing)?;
                if nothing {
                    let why = tr("No sound comes from the microphone now.");
                    t.row.set_text(tr("Record and compare"), Some(why))?;
                }
                Ok(())
            });
        });
        *self.runs.borrow_mut() = runs;
        Ok(())
    }

    fn play(&self, raw: bool) -> Result<()> {
        if self.doing.get() == Doing::Plays(raw) {
            return self.set(Doing::Nothing);
        }
        let Some(take) = self.take.borrow().clone() else {
            return Ok(());
        };
        self.quiet()?;
        self.set(Doing::Plays(raw))?;
        let turn = self.turn.get();
        let sound = kept().sound;
        let make = move || match raw {
            true => take,
            false => Arc::new(processed(&take, sound)),
        };
        *self.runs.borrow_mut() = page::play(make, move |heard| {
            with(|t| {
                if t.turn.get() != turn {
                    return Ok(());
                }
                t.set(Doing::Nothing)?;
                if heard {
                    return Ok(());
                }
                t.row.set_text(tr("Record and compare"), Some(unheard()))
            });
        });
        Ok(())
    }

    /// The user hears themselves, or no longer.
    fn hear_yourself(&self, on: bool) -> Result<()> {
        let turn = self.turned.get() + 1;
        self.turned.set(turn);
        // The headphones pulled out, or no speakers there at all.
        let ended = move || {
            with(|t| {
                if t.turned.get() != turn || t.hears.borrow().is_none() {
                    return Ok(());
                }
                t.quiet()?;
                let says = Some(yourself_says(false));
                t.yourself.set_text(tr("Hear yourself"), says)
            });
        };
        let hears = if on { page::monitor(ended) } else { None };
        *self.hears.borrow_mut() = hears;
        let says = Some(yourself_says(true));
        self.yourself.set_text(tr("Hear yourself"), says)
    }

    /// Nobody hears themselves any more.
    fn quiet(&self) -> Result<()> {
        drop(self.hears.borrow_mut().take());
        self.monitor.set_on(false)
    }

    fn fix(&self) {
        let Some((what, _)) = self.was.take() else {
            return;
        };
        match what {
            Loud::Boost => change(|k| k.sound.trim = (k.sound.trim - 6.0).max(0.0)),
            Loud::Comes => page::quieter(),
        }
        self.arrange();
    }

    /// The rows that have a place now.
    fn arrange(&self) {
        let keep = [true, true, true, self.was.get().is_some()];
        let group = self.group.clone();
        self.cx.change_tree(move |tree| {
            if let Err(e) = group.show_only(tree, &keep) {
                log(&e);
            }
        });
    }
}

impl Drop for Try {
    fn drop(&mut self) {
        // The page goes in the middle of a recording.
        if self.doing.get() == Doing::Records {
            page::hand_on(false);
        }
    }
}

impl Shows for Try {
    fn show(&self, _: &Kept) -> Result<()> {
        Ok(())
    }
}

/// The least noise of the last ten seconds, now that the last one's was
/// `noise`: while somebody speaks some of the voice counts as noise.
fn least(before: &mut VecDeque<f32>, noise: f32) -> f32 {
    if noise <= SILENCE + 1.0 {
        before.clear();
        return noise;
    }
    before.truncate(9);
    before.push_front(noise);
    before.iter().copied().fold(noise, f32::min)
}

/// How a room with noise of `level` is.
fn room(level: f32) -> &'static str {
    match level {
        ..=-65.0 => "Quiet: nothing to hear between your words.",
        ..=-50.0 => "A little noise, as most rooms have.",
        _ => "A lot of noise. Turn up the noise suppression, or bring the microphone closer.",
    }
}

impl Hears for Try {
    fn hear(&self, now: &Now) -> Result<()> {
        let found = now.heard.as_ref().and_then(|h| loud(&h.levels.peaks));
        let before = self.was.get();
        self.was.set(match (found, before) {
            (Some(what), _) => Some((what, SAID)),
            (None, Some((what, left))) if left > 0 => Some((what, left - 1)),
            _ => None,
        });
        let (was, is) = (before.map(|b| b.0), self.was.get().map(|b| b.0));
        if was != is {
            if let Some(what) = is {
                self.loud.set_text(
                    tr("Too loud"),
                    Some(tr(match what {
                        Loud::Comes => {
                            "The microphone itself is turned up too far in Windows: loud words break."
                        }
                        Loud::Boost => "The boost is too high: loud words break.",
                    })),
                )?;
            }
            self.arrange();
        }
        self.since.set(self.since.get() + 1);
        if self.since.get() < 30 {
            return Ok(());
        }
        self.since.set(0);
        let noise = now.heard.map_or(SILENCE, |h| h.levels.noise);
        let noise = least(&mut self.noise.borrow_mut(), noise);
        let name = tr("Noise in the room");
        if noise <= SILENCE + 1.0 {
            self.room.set_fact("—");
            return self
                .room
                .set_text(name, Some(tr("Measured while noise suppression is on.")));
        }
        let level = decibels(f64::from(noise.round()));
        self.room.set_fact(&level);
        let says = trf("{}. {}", &[&level, &tr(room(noise))]);
        self.room.set_text(name, Some(&says))
    }
}

/// A button that does something as long as it is held.
struct Held {
    button: Button,
    does: Box<dyn Fn(bool)>,
}

impl Widget for Held {
    fn node(&self) -> NodeId {
        self.button.node()
    }

    fn show(&self, tree: &Tree, scene: &mut Scene) -> Result<()> {
        self.button.show(tree, scene)
    }

    fn place(&self, tree: &Tree) -> Result<()> {
        self.button.place(tree)
    }

    fn interactive(&self, map: &mut HashMap<NodeId, Interactive>) {
        self.button.interactive(map);
    }

    fn input(&self, window: &Window, event: &Event) -> Result<bool> {
        if let Event::Press(n, on) = *event {
            if n == self.button.node() {
                (self.does)(on);
            }
        }
        self.button.input(window, event)
    }

    fn access(&self, out: &mut Vec<Access>) {
        self.button.access(out);
    }

    fn pin(&self, pin: Option<Pin>) -> Result<()> {
        self.button.pin(pin)
    }
}

/// The strip at the page's end, in `parent`.
pub(super) fn build(b: &mut Builder, parent: NodeId) -> Result<Vec<Found>> {
    let cx = Rc::clone(b.cx());
    let line = |b: &mut Builder| {
        b.tree().add(
            Kind::Stack(Stack::row().gap(space::SCALE[2]).align(Align::Center)),
            Props::default(),
        )
    };
    let (ends, holder) = (line(b), line(b));
    let record = Button::new(&cx, b.tree(), tr("Record"), Variant::Secondary)?;
    let play = |b: &mut Builder, name| Button::new(&cx, b.tree(), tr(name), Variant::Secondary);
    let plays = [play(b, "Play raw")?, play(b, "Play processed")?];
    b.tree().append(ends, holder);
    b.tree().append(ends, record.node());
    let row = SettingRow::new(
        &cx,
        b.tree(),
        None,
        tr("Record and compare"),
        Some(" "),
        Trailing::Control(ends),
    )?
    .wrap(b.tree())
    .told();

    let raw = Button::new(&cx, b.tree(), tr("Hold for raw"), Variant::Ghost)?;
    let monitor = Toggle::new(&cx, b.tree(), "")?;
    let yourself = SettingRow::new(
        &cx,
        b.tree(),
        None,
        tr("Hear yourself"),
        Some(yourself_says(true)),
        Trailing::Toggle(monitor.clone()),
    )?
    .wrap(b.tree())
    .beside(b.tree(), raw.node());

    let nothing = Trailing::Nothing;
    let room = SettingRow::new(
        &cx,
        b.tree(),
        None,
        tr("Noise in the room"),
        Some(" "),
        nothing,
    )?
    .wrap(b.tree())
    .fact("");
    let fix = Button::new(&cx, b.tree(), tr("Fix"), Variant::Secondary)?;
    let fixes = Trailing::Control(fix.node());
    let loud = SettingRow::new(&cx, b.tree(), None, tr("Too loud"), Some(" "), fixes)?
        .wrap(b.tree())
        .told();

    let found = vec![
        ("Record and compare", row.node(), record.node()),
        ("Hear yourself", yourself.node(), monitor.node()),
        ("Noise in the room", room.node(), room.node()),
    ];
    let rows = vec![row.clone(), yourself.clone(), room.clone(), loud.clone()];
    let group = SettingGroup::new(&cx, b.tree(), tr("Try it out"), rows)?;
    group.show_first(b.tree(), 3)?;
    b.tree().append(parent, group.node());
    b.live(group.clone());
    for button in [&record, &plays[0], &plays[1], &fix] {
        b.live(button.clone());
    }
    b.live(Held {
        button: raw.clone(),
        does: Box::new(page::hand_on),
    });

    let tries = Rc::new(Try {
        cx,
        group,
        row,
        record: record.clone(),
        plays: plays.clone(),
        holder,
        monitor: monitor.clone(),
        yourself,
        room,
        loud,
        take: RefCell::default(),
        doing: Cell::new(Doing::Nothing),
        turn: Cell::new(0),
        runs: RefCell::default(),
        hears: RefCell::default(),
        turned: Cell::new(0),
        was: Cell::new(None),
        since: Cell::new(30),
        noise: RefCell::default(),
    });
    TRY.with(|t| *t.borrow_mut() = Rc::downgrade(&tries));
    tries.set(Doing::Nothing)?;
    record.on_invoke(|| with(Try::record));
    plays[0].on_invoke(|| with(|t| t.play(true)));
    plays[1].on_invoke(|| with(|t| t.play(false)));
    fix.on_invoke(|| {
        with(|t| {
            t.fix();
            Ok(())
        });
    });
    monitor.on_change(|on| with(|t| t.hear_yourself(on)));
    hears(b, Rc::clone(&tries));
    follow(b, tries)?;
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;
    use vanta_audio::chain::STAGES;

    #[test]
    fn the_first_that_is_too_loud_is_said() {
        let mut peaks = [-20.0; STAGES];
        assert_eq!(loud(&peaks), None);
        peaks[Stage::Trim as usize] = 2.0;
        assert_eq!(loud(&peaks), Some(Loud::Boost));
        peaks[Stage::In as usize] = 0.0;
        assert_eq!(loud(&peaks), Some(Loud::Comes));
        // The limiter holds what goes out: that is no fault.
        let mut peaks = [-20.0; STAGES];
        peaks[Stage::Out as usize] = -0.1;
        assert_eq!(loud(&peaks), None);
    }

    #[test]
    fn a_voice_is_not_the_rooms_noise() {
        let mut before = VecDeque::new();
        for noise in [-58.0, -52.0, -51.0, -50.0] {
            assert_eq!(least(&mut before, noise), -58.0);
        }
        // A fan was turned on.
        for _ in 0..10 {
            least(&mut before, -40.0);
        }
        assert_eq!(least(&mut before, -40.0), -40.0);
        // Nothing comes: the next room is another.
        assert_eq!(least(&mut before, SILENCE), SILENCE);
        assert_eq!(least(&mut before, -30.0), -30.0);
    }
}
