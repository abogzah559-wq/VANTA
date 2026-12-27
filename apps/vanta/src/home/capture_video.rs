//! How the recorder is asked to make videos (`05` C2): what the settings
//! say as the recorder reads it ([`Video`]), and what this PC can make of
//! it ([`Pc`]).
//!
//! The recorder itself says which encoders the graphics card has
//! (`vanta-capture.exe --encoders`, which tries each one), on a thread, once
//! while the app runs; how the screen is that is captured is read each time:
//! the main one while the choice is automatic, where games open.

use std::cell::RefCell;
use std::rc::Rc;

use vanta_capture::codec::{
    output_size, Able, Codec, Preset, Rate, Video, BEST, EFFORT, FPS, LEAST, MAX_BITRATE,
    MIN_BITRATE,
};
use vanta_capture::protocol::Event;
use vanta_capture::source::{Pin, Source};
use vanta_capture::win::screens;
use vanta_core::settings::Settings;
use vanta_ui::Ui;

/// Bits in the settings' megabit.
const MEGA: u32 = 1_000_000;

/// The preset the settings name.
pub fn preset(s: &Settings) -> Preset {
    Preset::parse(&s.capture_preset).unwrap_or_default()
}

/// What "Custom" is: the options one by one.
pub fn custom(s: &Settings) -> Video {
    let bits = s
        .capture_bitrate
        .saturating_mul(MEGA)
        .clamp(MIN_BITRATE, MAX_BITRATE);
    Video {
        codec: Codec::parse(&s.capture_codec).unwrap_or_default(),
        rate: match s.capture_rate.as_str() {
            "cbr" => Rate::Constant(bits),
            "vbr" => Rate::Variable(bits),
            _ => Rate::Quality(s.capture_cq.clamp(BEST, LEAST)),
        },
        max_height: s.capture_max_height,
        fps: match s.capture_fps {
            0 => 0,
            n => n.clamp(FPS.0, FPS.1),
        },
        key_secs: s.capture_key_seconds.clamp(1, 10),
        effort: EFFORT,
        hdr: s.capture_hdr,
    }
}

/// What the settings ask of the recorder on a machine with these encoders.
pub fn wanted(s: &Settings, has: &[Able]) -> Video {
    of_preset(preset(s), s, has)
}

/// What `preset` asks, as [`wanted`].
pub fn of_preset(preset: Preset, s: &Settings, has: &[Able]) -> Video {
    match preset.video(has) {
        Some(v) => Video {
            hdr: s.capture_hdr,
            ..v
        },
        None => custom(s),
    }
}

/// Keeps `video` as the user's own ("Custom"). The way the encoder keeps
/// to a size and its quality are kept side by side: turning back to one
/// finds it as it was.
pub fn keep(s: &mut Settings, video: Video) {
    s.capture_preset = Preset::Custom.word().into();
    s.capture_codec = video.codec.word().into();
    s.capture_max_height = video.max_height;
    s.capture_fps = video.fps;
    s.capture_key_seconds = video.key_secs;
    s.capture_hdr = video.hdr;
    let (word, bits) = match video.rate {
        Rate::Quality(q) => {
            s.capture_cq = q;
            ("cq", None)
        }
        Rate::Constant(b) => ("cbr", Some(b)),
        Rate::Variable(b) => ("vbr", Some(b)),
    };
    s.capture_rate = word.into();
    if let Some(b) = bits {
        s.capture_bitrate = b / MEGA;
    }
}

/// What is captured, and what the graphics card can do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pc {
    /// The encoders of the card; none: only the software one.
    pub has: Vec<Able>,
    pub size: (u32, u32),
    /// It is a window or a part of a screen, and not all of one.
    pub part: bool,
    /// Pictures a second.
    pub refresh: u32,
    /// The screen is in HDR now.
    pub bright: bool,
}

impl Pc {
    /// The video's size and frames a second here.
    pub fn output(&self, v: &Video) -> ((u32, u32), u32) {
        let fps = match v.fps {
            0 => self.refresh.clamp(FPS.0, FPS.1),
            n => n,
        };
        (output_size(self.size.0, self.size.1, v.max_height), fps)
    }

    /// Bits a second a game takes, about.
    pub fn about(&self, v: &Video) -> u32 {
        let ((w, h), fps) = self.output(v);
        vanta_capture::codec::about(v.codec, v.rate, w, h, fps)
    }
}

#[derive(Default)]
struct State {
    pc: Option<Pc>,
    /// The last time it was asked nothing was answered.
    failed: bool,
    busy: bool,
    /// Who is told once the answer is there.
    waits: Vec<Box<dyn Fn()>>,
    fake: Option<Pc>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
}

/// This PC, once it was read.
pub fn pc() -> Option<Pc> {
    STATE.with(|s| s.borrow().pc.clone())
}

/// The recorder was asked, and did not answer.
pub fn failed() -> bool {
    STATE.with(|s| s.borrow().failed)
}

/// Tests: `pc` is what is read, and the recorder is not asked.
pub fn use_fake(pc: Option<Pc>) {
    STATE.with(|s| {
        *s.borrow_mut() = State {
            fake: pc,
            ..State::default()
        };
    });
}

/// Reads this PC on a thread and calls `changed` when it is other than it
/// was, or is not known as nothing answered. The encoders are asked for
/// once, unless the answer was none: the graphics driver may have been busy
/// starting.
pub fn read(ui: &Rc<Ui>, changed: impl Fn() + Send + 'static) {
    let Ok(poster) = ui.poster() else {
        return;
    };
    let known = STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.waits.push(Box::new(changed));
        if std::mem::replace(&mut s.busy, true) {
            return None;
        }
        let has = s.pc.as_ref().map(|p| p.has.clone()).unwrap_or_default();
        Some((has, s.fake.clone()))
    });
    let Some((has, fake)) = known else {
        return;
    };
    if fake.is_some() {
        poster.post(move || answered(fake));
        return;
    }
    let pin = super::capture_sources::pin();
    let started = std::thread::Builder::new()
        .name("vanta-encoders".into())
        .spawn(move || {
            let pc = look(has, &pin);
            poster.post(move || answered(pc));
        });
    if let Err(e) = started {
        STATE.with(|s| {
            let mut s = s.borrow_mut();
            s.busy = false;
            s.waits.clear();
        });
        crate::log::error("capture page", &e);
    }
}

/// What was read is there, none when nothing answered: with news, everyone
/// who asked meanwhile is told. The page is built again then, and asks
/// again: the same once more is no news.
fn answered(pc: Option<Pc>) {
    let waits = STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.busy = false;
        let waits = std::mem::take(&mut s.waits);
        let failed = std::mem::replace(&mut s.failed, pc.is_none()) != pc.is_none();
        let other = pc.is_some() && s.pc != pc;
        if other {
            s.pc = pc;
        }
        if failed || other {
            waits
        } else {
            Vec::new()
        }
    });
    for changed in waits {
        changed();
    }
}

/// The size of `source` on a screen of this size, when its window's is
/// `window`.
fn size_of(source: &Source, screen: (u32, u32), window: Option<(u32, u32)>) -> (u32, u32) {
    match source {
        Source::Screen(_) => screen,
        Source::Part { area, .. } => {
            let area = area.within(screen.0, screen.1);
            (area.w, area.h)
        }
        Source::Window { .. } => window.unwrap_or(screen),
    }
}

/// What `pin` captures now, with `has`, or what the recorder answers.
fn look(has: Vec<Able>, pin: &Pin) -> Option<Pc> {
    let has = if has.is_empty() { ask()? } else { has };
    let connected = |name: &str| screens::named(name).is_ok_and(|s| s.name == name);
    // Nothing chosen, or it is there no longer: the main screen.
    let source = pin.there(screens::is_there, connected).unwrap_or_default();
    let (screen, window) = match &source {
        Source::Window { handle, .. } => {
            (screens::of_window(*handle), screens::window_size(*handle))
        }
        Source::Screen(name) | Source::Part { screen: name, .. } => (screens::named(name), None),
    };
    let screen = match screen {
        Ok(s) => s,
        Err(e) => {
            crate::log::error("capture page", &e);
            return None;
        }
    };
    Some(Pc {
        has,
        size: size_of(&source, screen.size(), window),
        part: !matches!(source, Source::Screen(_)),
        refresh: screen.refresh(),
        bright: screen.hdr().is_some(),
    })
}

/// The program that records, beside this one.
use crate::recorder_host::PROGRAM as RECORDER;

/// What the recorder says when it is asked `word` and nothing else; `None`:
/// it does not answer.
pub(super) fn answer(word: &str) -> Option<String> {
    use std::os::windows::process::CommandExt;
    use windows::Win32::System::Threading::CREATE_NO_WINDOW;
    let answer = std::env::current_exe().and_then(|exe| {
        std::process::Command::new(exe.with_file_name(RECORDER))
            .arg(word)
            .stdin(std::process::Stdio::null())
            .creation_flags(CREATE_NO_WINDOW.0)
            .output()
    });
    match answer {
        Ok(out) => Some(String::from_utf8_lossy(&out.stdout).into_owned()),
        Err(e) => {
            crate::log::error("capture page", &e);
            None
        }
    }
}

/// The encoders the recorder finds; none when it does not answer.
pub fn ask() -> Option<Vec<Able>> {
    let said = answer("--encoders")?;
    let has = said.lines().find_map(|l| match Event::parse(l) {
        Some(Event::Encoders(has)) => Some(has),
        _ => None,
    });
    if has.is_none() {
        crate::log::error("capture page", &"the recorder named no encoders");
    }
    has
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pc(has: &[&str]) -> Pc {
        Pc {
            has: has.iter().map(|w| Able::parse(w).unwrap()).collect(),
            size: (3840, 2160),
            part: false,
            refresh: 144,
            bright: false,
        }
    }

    /// The page spoke of the main screen whatever was captured.
    #[test]
    fn a_part_and_a_window_have_their_own_size() {
        use vanta_capture::source::Area;
        let screen = (2560, 1440);
        let whole = Source::Screen(r"\\.\DISPLAY2".into());
        assert_eq!(size_of(&whole, screen, None), screen);
        let part = |x, w| Source::Part {
            screen: r"\\.\DISPLAY2".into(),
            area: Area::new(x, 0, w, 720),
        };
        assert_eq!(size_of(&part(0, 1280), screen, None), (1280, 720));
        // The screen has fewer pixels than when it was drawn.
        assert_eq!(size_of(&part(2000, 1280), screen, None), (560, 720));
        let window = Source::Window {
            handle: 7,
            inside: false,
        };
        assert_eq!(size_of(&window, screen, Some((800, 600))), (800, 600));
        assert_eq!(size_of(&window, screen, None), screen, "it just closed");
    }

    #[test]
    fn the_settings_start_as_balanced_and_so_does_custom() {
        let mut s = Settings::default();
        assert_eq!(preset(&s), Preset::Balanced);
        assert_eq!(wanted(&s, &[]), Video::default());
        s.capture_preset = "custom".into();
        assert_eq!(wanted(&s, &[]), Video::default());
        // A word from elsewhere.
        s.capture_preset = "ultra".into();
        assert_eq!(preset(&s), Preset::Balanced);
    }

    #[test]
    fn what_is_kept_is_what_is_wanted() {
        let mut s = Settings::default();
        for rate in [
            Rate::Quality(12),
            Rate::Constant(35_000_000),
            Rate::Variable(50_000_000),
        ] {
            let v = Video {
                codec: Codec::Av1,
                rate,
                max_height: 720,
                fps: 0,
                key_secs: 5,
                hdr: true,
                ..Video::default()
            };
            keep(&mut s, v);
            assert_eq!(preset(&s), Preset::Custom);
            assert_eq!(wanted(&s, &[]), v);
        }
        // Back to a quality: the one there was.
        s.capture_rate = "cq".into();
        assert_eq!(custom(&s).rate, Rate::Quality(12));
    }

    #[test]
    fn a_file_changed_by_hand_stays_in_bounds() {
        let mut s = Settings::default();
        s.capture_preset = "custom".into();
        s.capture_codec = "vp9".into();
        s.capture_rate = "vbr".into();
        s.capture_bitrate = u32::MAX;
        s.capture_fps = 5000;
        s.capture_key_seconds = 0;

        let v = custom(&s);
        assert_eq!(v.codec, Codec::H264);
        assert_eq!(v.rate, Rate::Variable(MAX_BITRATE));
        assert_eq!((v.fps, v.key_secs), (FPS.1, 1));
    }

    /// The page stayed on "Asking your graphics card…" when the panel had
    /// asked before it, and when nothing answered.
    #[test]
    fn everyone_who_asked_is_told_and_so_is_no_answer() {
        let told = Rc::new(std::cell::Cell::new(0));
        let ask = || {
            let told = Rc::clone(&told);
            let changed = Box::new(move || told.set(told.get() + 1));
            STATE.with(|s| s.borrow_mut().waits.push(changed));
        };
        ask();
        ask();
        answered(None);
        assert_eq!((told.get(), failed()), (2, true));
        // Built again, the page asks again: not without end.
        ask();
        answered(None);
        assert_eq!(told.get(), 2);
        ask();
        ask();
        answered(Some(pc(&["h264"])));
        assert_eq!((told.get(), failed()), (4, false));
        ask();
        answered(Some(pc(&["h264"])));
        assert_eq!(told.get(), 4);
    }

    #[test]
    fn hdr_is_no_part_of_a_preset() {
        let mut s = Settings::default();
        s.capture_hdr = true;
        for p in Preset::ALL {
            s.capture_preset = p.word().into();
            assert!(wanted(&s, &[]).hdr, "{p:?}");
        }
    }

    #[test]
    fn a_minute_here() {
        let pc = pc(&["h264", "hevc:10"]);
        let s = Settings::default();
        let v = wanted(&s, &pc.has);
        assert_eq!(pc.output(&v), ((2560, 1440), 60));
        let quality = of_preset(Preset::Quality, &s, &pc.has);
        assert_eq!(quality.codec, Codec::Hevc);
        assert_eq!(pc.output(&quality), ((3840, 2160), 60));
        let own = Video { fps: 0, ..v };
        assert_eq!(pc.output(&own).1, 144);
        assert!(pc.about(&own) > pc.about(&v));
        assert!(pc.about(&quality) > pc.about(&v));
    }
}
