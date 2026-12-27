//! What VANTA sets for the user by listening for some seconds (`06` M3):
//! the boost before everything else, the loudness apps get, and how the
//! room sounds when nobody speaks. Each is a row with a button; while it
//! listens the row says what to do.

use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use vanta_audio::chain::trim_for;
use vanta_audio::level::SILENCE;
use vanta_audio::link::Learn;
use vanta_audio::settings::{Engine, Settings};
use vanta_ui::view::Builder;
use vanta_ui::widgets::button::{Button, Variant};
use vanta_ui::widgets::frame::{SettingRow, Trailing};
use vanta_ui::widgets::Widget;
use windows::core::Result;

use super::microphone_knobs::gained;
use super::microphone_meters::{hears, with_ear, Hears, Now};
use super::microphone_sound::{change, follow, kept, log, Shows};
use crate::i18n::{tr, trf, trn};
use crate::microphone::sound::Kept;

/// The loudness of a voice in a call or a stream, LUFS.
const LOUDNESS: f32 = -18.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Helps {
    /// The boost.
    Level,
    /// The output, for [`LOUDNESS`].
    Loudness,
    /// The room's own noise.
    Room,
}

impl Helps {
    /// Its name, what it does, and its button.
    fn words(self) -> [&'static str; 3] {
        match self {
            Helps::Level => [
                "Set the boost for me",
                "Speak as you usually do, and VANTA finds it.",
                "Speak 5 seconds",
            ],
            Helps::Loudness => [
                "Match −18 LUFS",
                "As loud as calls and streams expect a voice to be.",
                "Speak 10 seconds",
            ],
            Helps::Room => [
                "Learn my room",
                "Be quiet for a moment, and VANTA learns the noise that is always there.",
                "Learn",
            ],
        }
    }

    fn listens(self) -> Duration {
        Duration::from_secs(match self {
            Helps::Level => 5,
            Helps::Loudness => 10,
            // The effect says when it has; at the latest then.
            Helps::Room => 8,
        })
    }
}

/// Why there is nothing to be had of it with these settings, and what to
/// do; none: there is.
fn idle(helps: Helps, s: &Settings) -> Option<&'static str> {
    match helps {
        // The others tell the noise from the voice by themselves.
        Helps::Room if s.engine != Engine::Classic => {
            Some("Only the Classic noise engine uses what it learns. Choose that engine first.")
        }
        // Loudness is told of what VANTA makes, and it makes nothing.
        Helps::Loudness if !s.on => {
            Some("Bypass is on, so there is no loudness to match. Turn it off first.")
        }
        _ => None,
    }
}

/// What came of it.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Came {
    To(f32),
    Learned,
    /// Nobody spoke.
    Nobody,
    /// No sound came.
    Nothing,
}

struct Helper {
    helps: Helps,
    row: SettingRow,
    button: Button,
    /// Since when it listens.
    since: Cell<Option<Instant>>,
    /// The seconds left, as the row says them.
    left: Cell<u64>,
    /// Why its button is grey ([`idle`]).
    why: Cell<Option<&'static str>>,
}

/// The output that brings a voice of `whole` LUFS, with `output` now, to
/// [`LOUDNESS`].
fn output_for(output: f32, whole: f32) -> f32 {
    half(output + LOUDNESS - whole).clamp(-24.0, 24.0)
}

/// On the half decibels the sliders go over.
fn half(db: f32) -> f32 {
    (db * 2.0).round() / 2.0
}

impl Helper {
    fn say(&self, text: &str) -> Result<()> {
        self.row.set_text(tr(self.helps.words()[0]), Some(text))
    }

    fn begin(&self) -> Result<()> {
        let there = with_ear(|ear, page| {
            let seat = ear.seat(page)?;
            match self.helps {
                Helps::Level => ear.keep(),
                Helps::Loudness => seat.tell_anew(),
                Helps::Room => seat.learn(Learn::Asked),
            }
            Some(())
        });
        if there.flatten().is_none() {
            return self.end(Came::Nothing);
        }
        self.since.set(Some(Instant::now()));
        self.left.set(0);
        self.button.set_enabled(false)
    }

    /// What it says while it listens, `left` seconds before its end.
    fn asks(&self, left: u64) -> String {
        match self.helps {
            Helps::Room => tr("Quiet, please: listening to the room…").to_owned(),
            _ => trn("Speak now: {} seconds more…", left, &[&left]),
        }
    }

    /// What came of it once `since` is long enough ago; none: it goes on.
    fn found(&self, since: Instant, now: &Now) -> Option<Came> {
        let over = since.elapsed() >= self.helps.listens();
        if self.helps == Helps::Room {
            let room = with_ear(|ear, page| ear.seat(page).and_then(|s| s.room())).flatten();
            if let Some(room) = room {
                change(|k| k.sound.room = room);
                return Some(Came::Learned);
            }
            return over.then_some(Came::Nothing);
        }
        if !over {
            return None;
        }
        Some(match (self.helps, now.heard) {
            (_, None) => Came::Nothing,
            (Helps::Level, Some(_)) => {
                let mut peaks = with_ear(|ear, _| ear.kept()).unwrap_or_default();
                match trim_for(&mut peaks) {
                    Some(trim) => {
                        let trim = half(trim);
                        change(|k| k.sound.trim = trim);
                        Came::To(trim)
                    }
                    None => Came::Nobody,
                }
            }
            (_, Some(h)) if h.levels.whole <= SILENCE + 1.0 => Came::Nobody,
            (_, Some(h)) => {
                let to = output_for(kept().sound.output, h.levels.whole);
                change(|k| k.sound.output = to);
                Came::To(to)
            }
        })
    }

    /// It listens no longer.
    fn stop(&self) {
        if self.since.take().is_some() && self.helps == Helps::Room {
            with_ear(|ear, page| ear.seat(page).map(|s| s.learn(Learn::No)));
        }
    }

    fn end(&self, came: Came) -> Result<()> {
        self.stop();
        self.button.set_enabled(self.why.get().is_none())?;
        let text = match (came, self.helps) {
            (Came::To(db), Helps::Level) => trf(
                "Set to {}: your voice peaks near −12 dB now.",
                &[&gained(db.into())],
            ),
            (Came::To(db), _) => trf("The output is {} now.", &[&gained(db.into())]),
            (Came::Learned, _) => tr("Learned: VANTA knows what your room sounds like.").to_owned(),
            (Came::Nobody, _) => {
                tr("Nobody spoke. Try again, as loud as you usually are.").to_owned()
            }
            (Came::Nothing, _) => tr("No sound comes from the microphone now.").to_owned(),
        };
        self.say(&text)
    }
}

impl Shows for Helper {
    fn show(&self, kept: &Kept) -> Result<()> {
        let why = idle(self.helps, &kept.sound);
        if self.why.replace(why) == why {
            return Ok(());
        }
        self.stop();
        self.button.set_enabled(why.is_none())?;
        self.say(tr(why.unwrap_or(self.helps.words()[1])))
    }
}

impl Hears for Helper {
    fn hear(&self, now: &Now) -> Result<()> {
        let Some(since) = self.since.get() else {
            return Ok(());
        };
        if let Some(came) = self.found(since, now) {
            return self.end(came);
        }
        let left = self.helps.listens().saturating_sub(since.elapsed());
        let left = left.as_secs_f32().ceil() as u64;
        if self.left.replace(left) != left {
            self.say(&self.asks(left))?;
        }
        Ok(())
    }
}

/// The row that does `helps`.
pub(super) fn row(b: &mut Builder, helps: Helps) -> Result<SettingRow> {
    let cx = Rc::clone(b.cx());
    let [name, says, does] = helps.words().map(tr);
    let button = Button::new(&cx, b.tree(), does, Variant::Secondary)?;
    let trailing = Trailing::Control(button.node());
    let row = SettingRow::new(&cx, b.tree(), None, name, Some(says), trailing)?
        .wrap(b.tree())
        .told();
    let helper = Rc::new(Helper {
        helps,
        row: row.clone(),
        button: button.clone(),
        since: Cell::new(None),
        left: Cell::new(0),
        why: Cell::new(None),
    });
    let weak = Rc::downgrade(&helper);
    button.on_invoke(move || {
        if let Some(Err(e)) = weak.upgrade().map(|h| h.begin()) {
            log(&e);
        }
    });
    b.live(button);
    hears(b, Rc::clone(&helper));
    follow(b, helper)?;
    Ok(row)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The room was learned for engines that never look at it, and with
    /// "Bypass" on the loudness was asked for ten seconds and never came.
    #[test]
    fn what_can_come_to_nothing_is_not_offered() {
        let mut s = Settings::default();
        assert_eq!(s.engine, Engine::Neural);
        assert!(idle(Helps::Room, &s).is_some());
        assert_eq!(idle(Helps::Loudness, &s), None);
        s.engine = Engine::Classic;
        assert_eq!(idle(Helps::Room, &s), None);
        s.on = false;
        assert!(idle(Helps::Loudness, &s).is_some());
        assert_eq!(idle(Helps::Level, &s), None, "that is what comes in");
        assert_eq!(idle(Helps::Room, &s), None);
    }

    #[test]
    fn the_output_brings_a_voice_to_its_loudness() {
        assert_eq!(output_for(0.0, -24.0), 6.0);
        assert_eq!(output_for(6.0, -18.2), 6.0);
        assert_eq!(output_for(3.0, -12.0), -3.0);
        assert_eq!(output_for(0.0, -60.0), 24.0, "no further than the slider");
    }
}
