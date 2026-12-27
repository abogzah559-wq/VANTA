//! The sound side (`05` C3): opens what is listened to, lays it on the
//! recorder's time ([`crate::sound`]) and gives the file's tracks as AAC.
//! It sleeps until a source has something, or, with none, a second at a
//! time: silence is written too, so that every track is as long as the
//! video.

use super::aac::Aac;
use super::taps::{Changes, On, Tap, Watch};
use super::{clock, Bell};
use crate::listen::{self, Listen};
use crate::sound::{belongs, to_i16, Desk, Voice, RATE};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};
use windows::core::{w, Result};
use windows::Win32::Foundation::HANDLE;
use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};
use windows::Win32::System::Threading::{
    AvRevertMmThreadCharacteristics, AvSetMmThreadCharacteristicsW,
};

/// Windows has something every 10 ms; it is taken this often: a quarter of
/// the wake-ups.
const ROUND: Duration = Duration::from_millis(40);

/// One app's sound, which Windows keeps for no longer than 40 ms.
const ROUND_APP: Duration = Duration::from_millis(20);

/// How often it looks with nothing to hear.
const STILL: Duration = Duration::from_secs(1);

/// How long a new source has until it is heard, whether it has sound by then
/// or not: it needs some 30 ms.
const OVER: Duration = Duration::from_millis(200);

/// What did not come this long after it was heard is silence, 100 ns.
const LATE: i64 = 1_000_000;

/// What is heard, and how it is kept.
#[derive(Debug, Clone, PartialEq)]
pub struct AudioOptions {
    /// What of the PC's sound; `None`: nothing.
    pub listen: Option<Listen>,
    pub mic: bool,
    /// How loud the PC's sound and the microphone are.
    pub gains: [f32; 2],
    /// Each in a track of its own too, after the mix.
    pub apart: bool,
    /// The process whose window is recorded.
    pub game: Option<u32>,
}

/// One encoded piece (1024 samples) of a track.
pub struct Packet {
    pub track: usize,
    pub time: i64,
    pub data: Vec<u8>,
}

pub enum AudioRequest {
    Gain(Voice, f32),
    /// Another window is recorded.
    Game(Option<u32>),
    /// Whether the meters are shown.
    Meters(bool),
    /// How far the sound is from its picture now, seconds; nothing: none
    /// was heard yet.
    Off(Sender<Option<f64>>),
    /// Something to see to: the capture ends.
    Wake,
}

pub enum AudioNews {
    /// The loudest of the PC's sound and of the microphone, 0 to 1.
    Levels([f32; 2]),
    /// This one is not recorded; the text says why.
    Missing(Voice, String),
}

/// Asks the sound side for something, from any thread.
#[derive(Clone)]
pub struct Requests {
    to: Sender<AudioRequest>,
    bell: Arc<Bell>,
}

impl Requests {
    pub fn send(&self, r: AudioRequest) {
        let _ = self.to.send(r);
        self.bell.ring();
    }
}

pub struct Inbox {
    from: Receiver<AudioRequest>,
    bell: Arc<Bell>,
}

pub fn requests() -> Result<(Requests, Inbox)> {
    let (to, from) = std::sync::mpsc::channel();
    let bell = Arc::new(Bell::new()?);
    let theirs = Arc::clone(&bell);
    Ok((Requests { to, bell: theirs }, Inbox { from, bell }))
}

/// What is to be open.
struct Ask {
    listen: Option<Listen>,
    game: Option<u32>,
    mic: bool,
    /// What is.
    have: Vec<On>,
}

/// What an [`Ask`] came to.
struct Opened {
    wanted: Vec<On>,
    taps: Vec<Tap>,
    /// Why one of the voices could not be opened.
    lost: [Option<String>; 2],
}

/// Opens the sources, on a thread of its own: it takes a tenth of a second,
/// and what is open already is to be taken in the meantime.
struct Opener<'a> {
    bell: &'a Arc<Bell>,
    changes: Arc<Changes>,
    watch: Option<Watch>,
}

impl Opener<'_> {
    /// What is to be open now. The output itself is as the device plays it,
    /// louder perhaps; the apps are as they play. Which of the two is heard
    /// stays the same while one thing is asked for.
    fn wanted(&mut self, ask: &Ask) -> Result<Vec<On>> {
        let watch = match &mut self.watch {
            Some(watch) => watch,
            none => none.insert(Watch::new(self.bell, &self.changes)?),
        };
        let none = Vec::new();
        let mut on = match (&ask.listen, ask.game) {
            (None, _) => Vec::new(),
            (Some(Listen::Everything), _) => vec![On::Output],
            (Some(Listen::Game), Some(game)) => vec![On::Process(game)],
            (Some(but), _) => {
                let out = if let Listen::But(out) = but {
                    out
                } else {
                    &none
                };
                let players = super::programs(&watch.players()?);
                let heard = listen::without(&players, out);
                watch.heed(&listen::silent(&players, out, &heard));
                heard.into_iter().map(On::Process).collect()
            }
        };
        if ask.mic {
            on.push(On::Mic);
        }
        Ok(on)
    }

    fn open(&mut self, ask: &Ask) -> Opened {
        let mut lost = [None, None];
        let wanted = self.wanted(ask).unwrap_or_else(|e| {
            // Nothing rather than what was to be left out.
            lost[0] = Some(e.message());
            if ask.mic {
                vec![On::Mic]
            } else {
                Vec::new()
            }
        });
        let mut taps = Vec::new();
        for on in &wanted {
            if ask.have.contains(on) {
                continue;
            }
            match Tap::open(*on, self.bell) {
                Ok(tap) => taps.push(tap),
                Err(e) => lost[voice_of(*on) as usize] = Some(e.message()),
            }
        }
        Opened { wanted, taps, lost }
    }

    /// Until nobody can ask any more.
    fn run(bell: &Arc<Bell>, changes: Arc<Changes>, asks: &Receiver<Ask>, to: &Sender<Opened>) {
        // SAFETY: this thread's own; it ends with it.
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let mut it = Opener {
            bell,
            changes,
            watch: None,
        };
        while let Ok(ask) = asks.recv() {
            let _ = to.send(it.open(&ask));
            bell.ring();
        }
    }
}

fn voice_of(on: On) -> Voice {
    if on == On::Mic {
        Voice::Mic
    } else {
        Voice::Pc
    }
}

struct Side {
    opts: AudioOptions,
    changes: Arc<Changes>,
    asks: Sender<Ask>,
    opened: Receiver<Opened>,
    /// The opener is at it; something changed since it was asked; and what
    /// it opens now may be a device that is no longer the default.
    busy: bool,
    again: bool,
    stale: Vec<On>,
    desk: Desk,
    taps: Vec<(u32, Tap)>,
    /// Those that are heard only until the ones after them have sound, and
    /// since when.
    leaving: Option<(Vec<u32>, Instant)>,
    /// The next source's number.
    next: u32,
    /// Something that is wanted could not be opened, or went away.
    broken: bool,
    /// What was last said to be missing.
    missing: [Option<String>; 2],
    /// The time of the first sample.
    start: i64,
}

impl Side {
    /// Has opened what is wanted and is not.
    fn ask(&mut self) {
        self.again = self.busy;
        if self.busy {
            return;
        }
        let ask = Ask {
            listen: self.opts.listen.clone(),
            game: self.opts.game,
            mic: self.opts.mic,
            have: self.taps.iter().map(|(_, t)| t.on).collect(),
        };
        self.stale.clear();
        self.busy = self.asks.send(ask).is_ok();
    }

    /// Another device is the default now.
    fn moved(&mut self, on: On) {
        self.keep(|_, _, tap| tap.on != on);
        self.stale.push(on);
    }

    /// Goes over to what was opened: the rest is closed only then, the PC's
    /// sound when what comes after it has some.
    fn settle(&mut self, opened: Opened, news: &mut dyn FnMut(AudioNews)) {
        self.busy = false;
        self.take();
        let (stale, wanted) = (std::mem::take(&mut self.stale), opened.wanted);
        let taps = opened.taps.into_iter().filter(|t| !stale.contains(&t.on));
        let taps: Vec<Tap> = taps.collect();
        let is_pc = |tap: &Tap| voice_of(tap.on) == Voice::Pc;
        // What came the last time may not have sound yet.
        let before = self.leaving.take();
        let after = before.is_some() || taps.iter().any(is_pc);
        self.keep(|_, _, tap| wanted.contains(&tap.on) || after && is_pc(tap));
        let old = self.taps.iter().filter(|(_, t)| !wanted.contains(&t.on));
        let old: Vec<u32> = old.map(|(id, _)| *id).collect();
        for tap in taps {
            self.next += 1;
            if is_pc(&tap) && !old.is_empty() {
                self.desk.add_behind(self.next, Voice::Pc);
            } else {
                self.desk.add(self.next, voice_of(tap.on));
            }
            self.taps.push((self.next, tap));
        }
        // With none before them, those that wait are heard at once.
        let since = before.map_or_else(Instant::now, |(_, since)| since);
        self.leaving = Some((old, since));
        self.go_over();
        self.broken = opened.lost.iter().any(Option::is_some);
        for (voice, lost) in Voice::ALL.into_iter().zip(opened.lost) {
            let told = &mut self.missing[voice as usize];
            if let (Some(why), None) = (&lost, &told) {
                news(AudioNews::Missing(voice, why.clone()));
            }
            *told = lost;
        }
        if self.again {
            self.ask();
        }
    }

    /// Closes the sources that others came for, once those have sound.
    fn go_over(&mut self) {
        let Some((old, since)) = &self.leaving else {
            return;
        };
        if self.desk.go_over(old, since.elapsed() >= OVER) {
            self.taps.retain(|(id, _)| !old.contains(id));
            self.leaving = None;
        }
    }

    /// Lets go of the sources that do not stay. True when one went.
    fn keep(&mut self, mut stays: impl FnMut(&mut Desk, u32, &Tap) -> bool) -> bool {
        let (desk, before) = (&mut self.desk, self.taps.len());
        self.taps.retain(|(id, tap)| {
            let stays = stays(desk, *id, tap);
            if !stays {
                desk.remove(*id);
            }
            stays
        });
        self.taps.len() < before
    }

    /// Takes what came. True when a source went away.
    fn take(&mut self) -> bool {
        let start = self.start;
        let place = |time: i64| (time - start) as f64 * f64::from(RATE) / 1e7;
        let gone = self.keep(|desk, id, tap| {
            tap.take(&mut |samples, at, follows| {
                let when = belongs(clock::of(at), clock::now());
                desk.lay(id, samples, place(when), follows);
            })
            .is_ok()
        });
        self.go_over();
        clock::bend(self.desk.bend());
        gone
    }
}

/// This thread comes before a game's at full load, as every player's does:
/// one app's sound is lost when it is taken 40 ms late.
struct Prompt(Option<HANDLE>);

impl Prompt {
    fn new() -> Self {
        // SAFETY: the name of a kind of work and a number written here.
        Self(unsafe { AvSetMmThreadCharacteristicsW(w!("Audio"), &mut 0) }.ok())
    }
}

impl Drop for Prompt {
    fn drop(&mut self) {
        if let Some(h) = self.0.take() {
            // SAFETY: given to this thread, which gives it back once.
            let _ = unsafe { AvRevertMmThreadCharacteristics(h) };
        }
    }
}

/// Runs the sound side until `stop`: every track's pieces go to `packet`,
/// from the first sample on, which is at the time `ready` is called.
pub fn run(
    opts: AudioOptions,
    stop: &AtomicBool,
    inbox: &Inbox,
    ready: impl FnOnce(),
    packet: impl FnMut(Packet),
    news: impl FnMut(AudioNews),
) -> Result<()> {
    let changes = Arc::new(Changes::default());
    std::thread::scope(|threads| {
        let (asks, asked) = mpsc::channel();
        let (tells, opened) = mpsc::channel();
        let (bell, theirs) = (&inbox.bell, Arc::clone(&changes));
        threads.spawn(move || Opener::run(bell, theirs, &asked, &tells));
        // It ends when `asks` is dropped with the rest of this side.
        hear(
            opts,
            stop,
            inbox,
            (asks, opened, changes),
            ready,
            packet,
            news,
        )
    })
}

fn hear(
    opts: AudioOptions,
    stop: &AtomicBool,
    inbox: &Inbox,
    (asks, opened, changes): (Sender<Ask>, Receiver<Opened>, Arc<Changes>),
    ready: impl FnOnce(),
    mut packet: impl FnMut(Packet),
    mut news: impl FnMut(AudioNews),
) -> Result<()> {
    let _prompt = Prompt::new();
    let desk = Desk::new(opts.gains, opts.apart);
    let mut encoders = Vec::new();
    for _ in 0..desk.tracks() {
        encoders.push(Aac::new()?);
    }
    let mut side = Side {
        opts,
        changes,
        asks,
        opened,
        busy: false,
        again: false,
        stale: Vec::new(),
        desk,
        taps: Vec::new(),
        leaving: None,
        next: 0,
        broken: false,
        missing: [None, None],
        start: clock::now(),
    };
    side.ask();
    if let Ok(first) = side.opened.recv() {
        side.settle(first, &mut news);
    }
    ready();
    let mut settled = Instant::now();
    let mut meters = false;
    while !stop.load(Ordering::Relaxed) {
        let mut other = false;
        if clock::paused() {
            for (_, tap) in &side.taps {
                tap.rest();
            }
            clock::wait_while_paused();
            side.desk.part();
            // A device may have been unplugged in the meantime.
            other = side.keep(|_, _, tap| tap.go_on().is_ok());
        }
        let rest = if side.desk.waits() { ROUND } else { STILL };
        let round = if side.taps.iter().any(|(_, t)| t.is_app()) {
            ROUND_APP
        } else {
            ROUND
        };
        // The first of it is taken at once, to see when it comes; from then
        // on with what comes in the meantime. Bell and sleep make a round.
        if inbox.bell.wait(rest) && side.desk.waits() {
            std::thread::sleep(round - Duration::from_millis(10));
        }
        while let Ok(r) = inbox.from.try_recv() {
            match r {
                AudioRequest::Gain(voice, gain) => side.desk.set_gain(voice, gain),
                AudioRequest::Game(game) => {
                    side.opts.game = game;
                    other = true;
                }
                AudioRequest::Meters(shown) => meters = shown,
                AudioRequest::Off(to) => {
                    let _ = to.send(side.desk.off());
                }
                AudioRequest::Wake => {}
            }
        }
        other |= side.take();
        while let Ok(opened) = side.opened.try_recv() {
            side.settle(opened, &mut news);
            settled = Instant::now();
        }
        if side.changes.output.swap(false, Ordering::AcqRel) {
            side.moved(On::Output);
            other = true;
        }
        if side.changes.mic.swap(false, Ordering::AcqRel) {
            side.moved(On::Mic);
            other = true;
        }
        other |= side.changes.apps.swap(false, Ordering::AcqRel);
        if other || (side.broken && !side.busy && settled.elapsed() >= STILL) {
            side.ask();
        }
        if meters {
            let levels = side.desk.peaks();
            news(AudioNews::Levels(levels));
        }
        let due = (clock::now() - side.start - LATE) as f64 * f64::from(RATE) / 1e7;
        while let Some(tracks) = side.desk.next(due as i64) {
            for (track, (sound, encoder)) in tracks.iter().zip(&mut encoders).enumerate() {
                for (place, data) in encoder.encode(&to_i16(sound))? {
                    let time = side.start + place * 10_000_000 / i64::from(RATE);
                    packet(Packet { track, time, data });
                }
            }
        }
    }
    Ok(())
}
